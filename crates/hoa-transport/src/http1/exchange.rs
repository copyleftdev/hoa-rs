//! One exchange: connect, handshake, send, read the response within every bound.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::future::Future;
use core::pin::Pin;
use core::time::Duration;

use hoa_core::ExecutionCertainty;
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HOST, HeaderValue, RETRY_AFTER};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};
use tokio_rustls::TlsConnector;

use super::io::{Io, drive};
use super::observe::{self, Event};
use super::{Connector, Failure, HttpError, Limits, Method, Outgoing, Received};
use crate::executor::Tick;
use crate::pool::Scheme;
use crate::timeout::{TimeoutClass, Timer};

/// Milliseconds since the exchange began, on tokio's clock (which tests may pause).
struct Clock(Instant);

impl Clock {
    fn now(&self) -> Tick {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(Tick::MAX)
    }

    fn at(&self, tick: Tick) -> Instant {
        let far = Duration::from_secs(u64::from(u32::MAX));
        self.0
            .checked_add(Duration::from_millis(tick))
            .unwrap_or_else(|| self.0 + far)
    }
}

/// Runs `work` until it finishes or the timer's next deadline passes.
async fn within<F: Future>(
    clock: &Clock,
    timer: &Timer,
    work: F,
) -> Result<F::Output, TimeoutClass> {
    match timer.deadline() {
        Some((tick, class)) => timeout_at(clock.at(tick), work).await.map_err(|_| class),
        None => Ok(work.await),
    }
}

fn error(failure: Failure, certainty: ExecutionCertainty) -> HttpError {
    HttpError {
        failure,
        certainty,
        status: None,
        partial: Vec::new(),
    }
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
    #[cfg(feature = "recorded")]
    Recorded(super::recorded::Recorded),
}

type Conn<S> = hyper::client::conn::http1::Connection<Io<S>, Full<Bytes>>;

impl Connector {
    /// Sends one request on a new connection and reads the whole response.
    ///
    /// # Errors
    /// An [`HttpError`] naming the failure and what it proves about execution.
    pub async fn exchange(&self, out: Outgoing<'_>, limits: Limits) -> Result<Received, HttpError> {
        observe::emit(Event::RequestEncoded {
            bytes: out.body.len(),
        });
        let result = self.run(&out, limits).await;
        observe::emit(match &result {
            Ok(got) => Event::RequestCompleted {
                status: got.status,
                bytes: got.body.len(),
            },
            Err(e) => {
                if matches!(e.failure, Failure::ResponseTooLarge { .. }) {
                    observe::emit(Event::ResourceLimitReached {
                        limit: limits.max_response_bytes.get(),
                    });
                }
                Event::RequestFailed {
                    failure: e.failure,
                    certainty: e.certainty,
                    status: e.status,
                }
            }
        });
        result
    }

    async fn run(&self, out: &Outgoing<'_>, limits: Limits) -> Result<Received, HttpError> {
        let clock = Clock(Instant::now());
        let mut timer = Timer::start(limits.timeouts, 0);
        match self.open(out, &clock, &mut timer).await? {
            Stream::Plain(s) => send(Io(s), out, limits, &clock, &mut timer).await,
            Stream::Tls(s) => send(Io(*s), out, limits, &clock, &mut timer).await,
            #[cfg(feature = "recorded")]
            Stream::Recorded(s) => send(Io(s), out, limits, &clock, &mut timer).await,
        }
    }

    async fn open(
        &self,
        out: &Outgoing<'_>,
        clock: &Clock,
        timer: &mut Timer,
    ) -> Result<Stream, HttpError> {
        let never = ExecutionCertainty::NotTransmitted;
        #[cfg(feature = "recorded")]
        if let Some(response) = &self.recorded {
            timer.connected(clock.now(), false);
            return Ok(Stream::Recorded(super::recorded::Recorded::new(
                response.clone(),
            )));
        }
        let key = &out.target.key;
        let tls = match (key.scheme, &self.tls) {
            (Scheme::Https, Some(config)) => Some(TlsConnector::from(config.clone())),
            (Scheme::Http, _) => None,
            (Scheme::Https, None) => return Err(error(Failure::InvalidTarget, never)),
        };
        let tcp = within(
            clock,
            timer,
            TcpStream::connect((key.host.as_str(), key.port)),
        )
        .await
        .map_err(|class| error(Failure::Timeout(class), never))?
        .map_err(|_| error(Failure::Connect, never))?;
        let _nodelay = tcp.set_nodelay(true);
        let Some(connector) = tls else {
            timer.connected(clock.now(), false);
            return Ok(Stream::Plain(tcp));
        };
        timer.connected(clock.now(), true);
        let name = ServerName::try_from(key.host.clone())
            .map_err(|_| error(Failure::InvalidTarget, never))?;
        let stream = within(clock, timer, connector.connect(name, tcp))
            .await
            .map_err(|class| error(Failure::Timeout(class), never))?
            .map_err(|_| error(Failure::Tls, never))?;
        timer.handshaken(clock.now());
        Ok(Stream::Tls(Box::new(stream)))
    }
}

fn request(out: &Outgoing<'_>) -> Option<hyper::Request<Full<Bytes>>> {
    let key = &out.target.key;
    let default_port = matches!(
        (key.scheme, key.port),
        (Scheme::Https, 443) | (Scheme::Http, 80)
    );
    let host = if default_port {
        key.host.clone()
    } else {
        format!("{}:{}", key.host, key.port)
    };
    let method = match out.method {
        Method::Get => hyper::Method::GET,
        Method::Post => hyper::Method::POST,
    };
    let mut builder = hyper::Request::builder()
        .method(method)
        .uri(out.target.path.as_str())
        .header(HOST, host);
    if let Some(kind) = out.content_type {
        builder = builder.header(CONTENT_TYPE, kind);
    }
    if let Some(credentials) = out.credentials {
        let mut value = HeaderValue::from_str(credentials.authorization()).ok()?;
        value.set_sensitive(true);
        builder = builder.header(AUTHORIZATION, value);
    }
    for (name, value) in out.headers {
        let value = HeaderValue::from_str(value).ok()?;
        builder = builder.header(*name, value);
    }
    builder
        .body(Full::new(Bytes::copy_from_slice(out.body)))
        .ok()
}

async fn send<S>(
    io: Io<S>,
    out: &Outgoing<'_>,
    limits: Limits,
    clock: &Clock,
    timer: &mut Timer,
) -> Result<Received, HttpError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let never = ExecutionCertainty::NotTransmitted;
    let unknown = ExecutionCertainty::Unknown;
    let req = request(out).ok_or_else(|| error(Failure::InvalidTarget, never))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|_| error(Failure::Protocol, never))?;
    let mut conn: Pin<Box<Conn<S>>> = Box::pin(conn);
    let response = within(clock, timer, drive(&mut conn, sender.send_request(req)))
        .await
        .map_err(|class| error(Failure::Timeout(class), unknown))?
        .and_then(Result::ok)
        .ok_or_else(|| error(Failure::Protocol, unknown))?;
    timer.headers(clock.now());
    let status = response.status().as_u16();
    observe::emit(Event::ResponseHeadersReceived { status });
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let declared = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let max = limits.max_response_bytes.get();
    if declared.is_some_and(|d| u64::try_from(max).is_ok_and(|m| d > m)) {
        let failure = Failure::ResponseTooLarge { declared };
        return Err(HttpError {
            failure,
            certainty: unknown,
            status: Some(status),
            partial: Vec::new(),
        });
    }
    let body = read_body(&mut conn, response.into_body(), max, clock, timer)
        .await
        .map_err(|(failure, partial)| HttpError {
            failure,
            certainty: unknown,
            status: Some(status),
            partial,
        })?;
    Ok(Received {
        status,
        retry_after,
        body,
    })
}

/// Reads the body frame by frame. Each data frame is a stream event for the idle timer. Stops
/// at the first byte past `max`, keeping only the first `max` bytes.
async fn read_body<S>(
    conn: &mut Pin<Box<Conn<S>>>,
    mut body: Incoming,
    max: usize,
    clock: &Clock,
    timer: &mut Timer,
) -> Result<Vec<u8>, (Failure, Vec<u8>)>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut out = Vec::new();
    // Every data frame but the last carries at least one byte, so `max` + 2 frames suffice.
    for _ in 0..max.saturating_add(2) {
        let frame = match within(clock, timer, drive(conn, body.frame())).await {
            Err(class) => return Err((Failure::Timeout(class), out)),
            Ok(None | Some(Some(Err(_)))) => return Err((Failure::Protocol, out)),
            Ok(Some(None)) => return Ok(out),
            Ok(Some(Some(Ok(frame)))) => frame,
        };
        let Ok(data) = frame.into_data() else {
            continue;
        };
        if out.len().saturating_add(data.len()) > max {
            let room = max.saturating_sub(out.len());
            out.extend_from_slice(data.get(..room).unwrap_or_default());
            return Err((Failure::ResponseTooLarge { declared: None }, out));
        }
        out.extend_from_slice(&data);
        timer.event(clock.now());
    }
    Err((Failure::Protocol, out))
}
