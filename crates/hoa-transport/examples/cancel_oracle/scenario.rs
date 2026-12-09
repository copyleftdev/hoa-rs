//! One scenario: a local server, an exchange that may be dropped, and a fresh exchange after.

use core::future::Future;
use core::num::{NonZeroU64, NonZeroUsize};
use core::pin::Pin;
use core::task::{Context, Poll};
use core::time::Duration;

use hoa_transport::http1::{Connector, Limits, Method, Outgoing, Received, Target};
use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
use hoa_transport::timeout::Timeouts;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

/// How long the server waits to accept, and then for the client to close: a harness bound.
const WAIT: Duration = Duration::from_millis(500);
/// Most reads the server makes on one socket; a bound on its loops.
const MAX_READS: usize = 4096;
/// Response limit for the exchange; the oversized scenario streams past it.
const MAX_BODY: usize = 64;

/// Whether the server saw its socket close once the client was done.
pub(crate) enum Closed {
    Yes,
    No,
    NotConnected,
}

/// Whether the exchange ran to its end or was dropped.
pub(crate) enum End {
    Completed,
    Dropped,
}

/// What one case observed.
pub(crate) struct Outcome {
    pub(crate) polls: u32,
    pub(crate) end: End,
    pub(crate) closed: Closed,
    pub(crate) reused: bool,
}

/// The server's reply: parts written with a pause after each.
fn reply(name: &str) -> Option<(Vec<&'static [u8]>, Duration)> {
    let ms = Duration::from_millis;
    Some(match name {
        "whole" => (
            vec![b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"],
            ms(0),
        ),
        "slow_head" => (
            vec![b"", b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"],
            ms(3),
        ),
        "streamed" => (
            vec![
                b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n",
                b"abcd",
                b"efgh",
                b"ijkl",
            ],
            ms(2),
        ),
        "error" => (
            vec![b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 2\r\n\r\n{}"],
            ms(0),
        ),
        "oversized" => (
            vec![
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
                b"28\r\n0123456789012345678901234567890123456789\r\n",
                b"28\r\n0123456789012345678901234567890123456789\r\n",
                b"0\r\n\r\n",
            ],
            ms(2),
        ),
        _ => return None,
    })
}

/// Reads until the client closes or `MAX_READS`; true when it closed.
async fn until_closed(socket: &mut TcpStream) -> bool {
    let mut buf = [0_u8; 512];
    for _ in 0..MAX_READS {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => return true,
            Ok(_) => {}
        }
    }
    false
}

/// Reads the request head; false if the client closed first.
async fn head(socket: &mut TcpStream) -> bool {
    let mut seen: Vec<u8> = Vec::new();
    let mut byte = [0_u8; 1];
    for _ in 0..MAX_READS {
        if seen.ends_with(b"\r\n\r\n") {
            return true;
        }
        match socket.read(&mut byte).await {
            Ok(0) | Err(_) => return false,
            Ok(_) => seen.extend_from_slice(&byte),
        }
    }
    true
}

async fn serve(listener: TcpListener, parts: Vec<&'static [u8]>, pause: Duration) -> Closed {
    let Ok(Ok((mut socket, _))) = timeout(WAIT, listener.accept()).await else {
        return Closed::NotConnected;
    };
    let wrote = match timeout(WAIT, head(&mut socket)).await {
        Ok(true) => write_parts(&mut socket, parts, pause).await,
        Ok(false) => return Closed::Yes,
        Err(_) => true,
    };
    if !wrote {
        return Closed::Yes;
    }
    match timeout(WAIT, until_closed(&mut socket)).await {
        Ok(true) => Closed::Yes,
        Ok(false) | Err(_) => Closed::No,
    }
}

/// Writes each part; false once the client has gone.
async fn write_parts(socket: &mut TcpStream, parts: Vec<&'static [u8]>, pause: Duration) -> bool {
    for part in parts {
        if !part.is_empty() && socket.write_all(part).await.is_err() {
            return false;
        }
        sleep(pause).await;
    }
    true
}

/// Polls `inner` `drop_at` times, then drops it at the next wake; 0 never drops.
struct DropAt<F> {
    inner: Option<Pin<Box<F>>>,
    polls: u32,
    drop_at: u32,
}

impl<F: Future> Future for DropAt<F> {
    type Output = (End, u32);

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        if this.drop_at != 0 && this.polls >= this.drop_at {
            this.inner = None;
            return Poll::Ready((End::Dropped, this.polls));
        }
        let Some(inner) = this.inner.as_mut() else {
            return Poll::Ready((End::Dropped, this.polls));
        };
        this.polls = this.polls.saturating_add(1);
        match inner.as_mut().poll(cx) {
            Poll::Ready(_) => {
                this.inner = None;
                Poll::Ready((End::Completed, this.polls))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

fn limits() -> Option<Limits> {
    let ms = NonZeroU64::new;
    Some(Limits {
        timeouts: Timeouts {
            connect: ms(500)?,
            tls: ms(500)?,
            response_header: ms(300)?,
            total: ms(1_000)?,
            stream_idle: ms(300)?,
        },
        max_response_bytes: NonZeroUsize::new(MAX_BODY)?,
    })
}

fn target(port: u16) -> Target {
    let key = PoolKey {
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port,
        tls: TlsProfile(0),
        credential: CredentialScope(0),
    };
    Target {
        key,
        path: "/v1/systemone".into(),
    }
}

async fn exchange(connector: &Connector, port: u16, limits: Limits) -> Option<Received> {
    let target = target(port);
    let out = Outgoing {
        method: Method::Post,
        target: &target,
        body: br#"{"model":"jev-latest"}"#,
        content_type: Some("application/json"),
        credentials: None,
        headers: &[],
    };
    connector.exchange(out, limits).await.ok()
}

/// Runs one case: the scenario, dropped at `drop_at`, then a fresh exchange on the same connector.
pub(crate) async fn case(name: &str, drop_at: u32) -> Option<Outcome> {
    let (parts, pause) = reply(name)?;
    let limits = limits()?;
    let connector = Connector::plain();
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let run = DropAt {
        inner: Some(Box::pin(exchange(&connector, port, limits))),
        polls: 0,
        drop_at,
    };
    let (closed, (end, polls)) = tokio::join!(serve(listener, parts, pause), run);
    let (fresh_parts, _) = reply("whole")?;
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let (_, fresh) = tokio::join!(
        serve(listener, fresh_parts, Duration::ZERO),
        exchange(&connector, port, limits)
    );
    let reused = fresh.is_some_and(|r| r.status == 200);
    Some(Outcome {
        polls,
        end,
        closed,
        reused,
    })
}
