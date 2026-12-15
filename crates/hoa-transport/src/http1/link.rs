//! An open connection: hyper's two halves, which stay together while the connection is idle.

use alloc::boxed::Box;
use core::future::{Future, poll_fn};
use core::pin::Pin;
use core::task::Poll;

use hoa_core::ExecutionCertainty;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::client::conn::http1::{Connection, SendRequest, handshake};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use super::exchange::{Broken, Clock, error, send};
use super::io::Io;
use super::{Failure, HttpError, Limits, Outgoing, Received};
use crate::timeout::Timer;

type Conn<S> = Connection<Io<S>, Full<Bytes>>;

/// The half that carries the bytes. It moves only while an exchange polls it.
pub(super) type Driven<S> = Pin<Box<Conn<S>>>;

/// One connection over `S`.
pub(super) struct Wire<S: AsyncRead + AsyncWrite + Unpin> {
    pub(super) sender: SendRequest<Full<Bytes>>,
    pub(super) conn: Driven<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> Wire<S> {
    /// Starts HTTP/1.1 on an open stream. Nothing is written yet.
    pub(super) async fn start(stream: S) -> Result<Self, HttpError> {
        let (sender, conn) = handshake(Io(stream))
            .await
            .map_err(|_| error(Failure::Protocol, ExecutionCertainty::NotTransmitted))?;
        let conn: Driven<S> = Box::pin(conn);
        Ok(Self { sender, conn })
    }

    /// Whether the connection is open with nothing left of the last exchange: the request was
    /// written whole, the response read whole, and neither side asked to close.
    async fn reusable(&mut self) -> bool {
        poll_fn(|cx| {
            let open = self.conn.as_mut().poll(cx).is_pending();
            Poll::Ready(open && self.sender.is_ready())
        })
        .await
    }
}

/// A connection over any stream the connector opens.
pub(super) enum Link {
    Plain(Wire<TcpStream>),
    Tls(Wire<TlsStream<TcpStream>>),
    #[cfg(feature = "recorded")]
    Recorded(Wire<super::recorded::Recorded>),
}

impl Link {
    /// Sends one request and reads the whole response.
    pub(super) async fn converse(
        &mut self,
        out: &Outgoing<'_>,
        limits: Limits,
        clock: &Clock,
        timer: &mut Timer,
    ) -> Result<Received, Broken> {
        match self {
            Self::Plain(wire) => send(wire, out, limits, clock, timer).await,
            Self::Tls(wire) => send(wire, out, limits, clock, timer).await,
            #[cfg(feature = "recorded")]
            Self::Recorded(wire) => send(wire, out, limits, clock, timer).await,
        }
    }

    /// Whether another exchange may use this connection.
    pub(super) async fn reusable(&mut self) -> bool {
        match self {
            Self::Plain(wire) => wire.reusable().await,
            Self::Tls(wire) => wire.reusable().await,
            #[cfg(feature = "recorded")]
            Self::Recorded(wire) => wire.reusable().await,
        }
    }
}
