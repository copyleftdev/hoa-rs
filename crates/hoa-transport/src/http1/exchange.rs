//! One exchange: take or open a connection, send, read the response within every bound.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::future::Future;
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

use super::io::drive;
use super::link::{Driven, Link, Wire};
use super::observe::{self, Event};
use super::reuse::Shared;
use super::{Connector, Failure, HttpError, Limits, Method, Outgoing, Received};
use crate::executor::Tick;
use crate::pool::Scheme;
use crate::timeout::{TimeoutClass, Timer};

/// Milliseconds since the exchange began, on tokio's clock (which tests may pause).
pub(super) struct Clock(Instant);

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

pub(super) fn error(failure: Failure, certainty: ExecutionCertainty) -> HttpError {
    HttpError {
        failure,
        certainty,
        status: None,
        partial: Vec::new(),
    }
}

/// How an exchange on one connection failed.
pub(super) enum Broken {
    /// hyper handed the request back: the connection had closed before any byte of it was
    /// written, so sending it on another connection is a first send, not a resend.
    Unsent,
    /// Anything else, with what it proved.
    Failed(HttpError),
}

impl Broken {
    fn into_error(self) -> HttpError {
        match self {
            Self::Unsent => error(Failure::Protocol, ExecutionCertainty::Unknown),
            Self::Failed(e) => e,
        }
    }
}

impl Connector {
    /// Sends one request and reads the whole response: on a new connection, or with
    /// [`pooled`](Self::pooled) on one kept from an earlier exchange when there is one.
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
        if let Some(shared) = &self.pool {
            return self.run_pooled(shared, out, limits, &clock).await;
        }
        let mut timer = Timer::start(limits.timeouts, 0);
        let mut link = self.open(out, &clock, &mut timer).await?;
        link.converse(out, limits, &clock, &mut timer)
            .await
            .map_err(Broken::into_error)
    }

    /// Runs on a kept connection if the pool has one for this key, else on a new one. Waiting
    /// for a connection at a pool limit counts against the connect timeout. A lease that is
    /// dropped without `keep` closes its connection, so every early return here does too.
    async fn run_pooled(
        &self,
        shared: &Arc<Shared>,
        out: &Outgoing<'_>,
        limits: Limits,
        clock: &Clock,
    ) -> Result<Received, HttpError> {
        let never = ExecutionCertainty::NotTransmitted;
        // Each turn but the last discards one kept connection the server had closed.
        for _ in 0..=shared.max_connections() {
            let mut timer = Timer::start(limits.timeouts, 0);
            let mut lease = within(clock, &timer, shared.lease(&out.target.key))
                .await
                .map_err(|class| error(Failure::Timeout(class), never))?;
            let kept = lease.take();
            let reused = kept.is_some();
            let mut link = if let Some(link) = kept {
                timer.connected(clock.now(), false);
                // Nothing watched this connection while it was idle. Yielding once
                // lets the runtime collect a close that has already arrived.
                tokio::task::yield_now().await;
                link
            } else {
                self.open(out, clock, &mut timer).await?
            };
            match link.converse(out, limits, clock, &mut timer).await {
                Ok(got) => {
                    if link.reusable().await {
                        lease.keep(link);
                    }
                    return Ok(got);
                }
                Err(Broken::Unsent) if reused => {}
                Err(broken) => return Err(broken.into_error()),
            }
        }
        Err(error(Failure::Connect, never))
    }

    async fn open(
        &self,
        out: &Outgoing<'_>,
        clock: &Clock,
        timer: &mut Timer,
    ) -> Result<Link, HttpError> {
        let never = ExecutionCertainty::NotTransmitted;
        #[cfg(feature = "recorded")]
        if let Some(response) = &self.recorded {
            timer.connected(clock.now(), false);
            let stream = super::recorded::Recorded::new(response.clone());
            return Wire::start(stream).await.map(Link::Recorded);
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
            return Wire::start(tcp).await.map(Link::Plain);
        };
        timer.connected(clock.now(), true);
        let name = ServerName::try_from(key.host.clone())
            .map_err(|_| error(Failure::InvalidTarget, never))?;
        let stream = within(clock, timer, connector.connect(name, tcp))
            .await
            .map_err(|class| error(Failure::Timeout(class), never))?
            .map_err(|_| error(Failure::Tls, never))?;
        timer.handshaken(clock.now());
        Wire::start(stream).await.map(Link::Tls)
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

/// Sends the request on `wire` and reads the whole response.
pub(super) async fn send<S>(
    wire: &mut Wire<S>,
    out: &Outgoing<'_>,
    limits: Limits,
    clock: &Clock,
    timer: &mut Timer,
) -> Result<Received, Broken>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let never = ExecutionCertainty::NotTransmitted;
    let unknown = ExecutionCertainty::Unknown;
    let req = request(out).ok_or_else(|| Broken::Failed(error(Failure::InvalidTarget, never)))?;
    let Wire { sender, conn } = wire;
    let response = within(clock, timer, drive(conn, sender.try_send_request(req)))
        .await
        .map_err(|class| Broken::Failed(error(Failure::Timeout(class), unknown)))?;
    let response = match response {
        Some(Ok(response)) => response,
        Some(Err(mut e)) => {
            return Err(if e.take_message().is_some() {
                Broken::Unsent
            } else {
                Broken::Failed(error(Failure::Protocol, unknown))
            });
        }
        None => return Err(Broken::Failed(error(Failure::Protocol, unknown))),
    };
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
        return Err(Broken::Failed(HttpError {
            failure,
            certainty: unknown,
            status: Some(status),
            partial: Vec::new(),
        }));
    }
    let body = read_body(conn, response.into_body(), max, clock, timer)
        .await
        .map_err(|(failure, partial)| {
            Broken::Failed(HttpError {
                failure,
                certainty: unknown,
                status: Some(status),
                partial,
            })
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
    conn: &mut Driven<S>,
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
