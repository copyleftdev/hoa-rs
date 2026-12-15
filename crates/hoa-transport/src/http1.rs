//! The HTTP/1.1 adapter, behind the `http1` feature: tokio sockets, hyper's HTTP/1.1
//! client connection and rustls. The consumer supplies the TLS configuration; HOA ships no root
//! store and makes no trust decision.
//!
//! - **No background work.** The connection is driven inside the caller's own future;
//!   nothing is spawned, so dropping the future stops everything.
//! - **Timeouts.** Every phase is bounded by a [`Timer`](crate::timeout::Timer) on a
//!   millisecond clock: connect, TLS, response header, total, and stream idle between body
//!   frames.
//! - **Response size.** A declared `Content-Length` over the limit is refused before
//!   the body is read, and a body is refused as soon as its bytes pass the limit. The rest is
//!   never buffered.
//! - **Certainty.** A failure before the request reaches hyper is `NotTransmitted`;
//!   any later failure is `Unknown`, because bytes may have been written.
//! - **Connections.** Each exchange opens its own connection, and over HTTPS its own TLS
//!   handshake; none is reused. [`Connector::pooled`] changes that: it keeps connections within
//!   the caller's [`PoolLimits`] and reuses one only for the same [`PoolKey`].

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use hoa_core::ExecutionCertainty;

use crate::credentials::Credentials;
use crate::pool::PoolKey;
use crate::timeout::{TimeoutClass, Timeouts};

mod exchange;
mod io;
mod link;
mod observe;
#[cfg(feature = "recorded")]
mod recorded;
mod reuse;

pub use reuse::PoolLimits;

/// Where a request goes: the pool key and the request path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// Scheme, host, port, TLS profile and credential scope.
    pub key: PoolKey,
    /// The path, such as `/v1/systemone`.
    pub path: String,
}

/// The request method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
}

/// One request.
#[derive(Debug)]
pub struct Outgoing<'a> {
    /// `GET` or `POST`.
    pub method: Method,
    /// Where it goes.
    pub target: &'a Target,
    /// The body, sent as given.
    pub body: &'a [u8],
    /// The `Content-Type`, if any.
    pub content_type: Option<&'static str>,
    /// Credentials for the `Authorization` header, if any.
    pub credentials: Option<&'a Credentials>,
    /// Further headers, each sent as given, such as `A2A-Version`. A name or value
    /// HTTP refuses fails the exchange as `InvalidTarget` before anything is sent.
    pub headers: &'a [(&'static str, &'a str)],
}

/// Bounds for one exchange. Timeouts are in milliseconds. None has a default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The five timeout classes.
    pub timeouts: Timeouts,
    /// The largest response body accepted.
    pub max_response_bytes: NonZeroUsize,
}

/// A response that arrived whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    /// The HTTP status.
    pub status: u16,
    /// `Retry-After`, exactly as received, if present and visible ASCII.
    pub retry_after: Option<String>,
    /// The body, exactly as received.
    pub body: Vec<u8>,
}

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The target's host or port is unusable, or the scheme does not match the connector.
    InvalidTarget,
    /// The TCP connection failed.
    Connect,
    /// The TLS handshake failed.
    Tls,
    /// A timeout class fired.
    Timeout(TimeoutClass),
    /// The peer broke HTTP/1.1, or the connection failed mid-exchange.
    Protocol,
    /// The body would pass `max_response_bytes`; `declared` is the `Content-Length` if that is
    /// how it was known.
    ResponseTooLarge {
        /// The declared length.
        declared: Option<u64>,
    },
}

/// A failed exchange.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    /// What went wrong.
    pub failure: Failure,
    /// What the attempt proved about execution.
    pub certainty: ExecutionCertainty,
    /// The status, if headers arrived.
    pub status: Option<u16>,
    /// Body bytes received before the failure, never more than `max_response_bytes`.
    pub partial: Vec<u8>,
}

/// Opens connections, plain or over the consumer's TLS configuration.
#[derive(Clone, Debug)]
pub struct Connector {
    tls: Option<Arc<rustls::ClientConfig>>,
    pool: Option<Arc<reuse::Shared>>,
    #[cfg(feature = "recorded")]
    recorded: Option<Arc<[u8]>>,
}

impl Connector {
    /// Plain HTTP only.
    #[must_use]
    pub const fn plain() -> Self {
        Self {
            tls: None,
            pool: None,
            #[cfg(feature = "recorded")]
            recorded: None,
        }
    }

    /// HTTPS with the consumer's TLS configuration; HOA adds no root and changes no setting.
    #[must_use]
    pub const fn tls(config: Arc<rustls::ClientConfig>) -> Self {
        Self {
            tls: Some(config),
            pool: None,
            #[cfg(feature = "recorded")]
            recorded: None,
        }
    }

    /// Keeps connections and reuses them, within `limits`. Clones made from the result share
    /// its connections; calling this again starts a separate pool.
    ///
    /// - A connection carries another request only for the same [`PoolKey`], and only if its
    ///   last exchange ended cleanly. An error, a timeout, a dropped future or a
    ///   `Connection: close` ends it.
    /// - At a limit the exchange waits for a connection, as part of `connect` and `total`. If
    ///   none frees in time it fails with `Timeout(Connect)` and `NotTransmitted`. An idle
    ///   connection for another key is closed if it is in the way.
    /// - A connection the server closed while it was idle is replaced if none of the request
    ///   had been written. Once any byte may have been written a failure is `Unknown`, as on a
    ///   new connection, and HOA does not send the request again.
    /// - Nothing runs in the background, so an idle connection past `idle_expiry`
    ///   stays open until the next exchange or until the last clone is dropped.
    #[must_use]
    pub fn pooled(self, limits: PoolLimits) -> Self {
        Self {
            pool: Some(Arc::new(reuse::Shared::new(limits))),
            ..self
        }
    }

    /// No socket: every exchange writes its request into memory and reads `response`, one
    /// complete recorded HTTP/1.1 response, whatever the target. For
    /// local-overhead benchmarks and tests; feature `recorded`.
    #[cfg(feature = "recorded")]
    #[must_use]
    pub const fn recorded(response: Arc<[u8]>) -> Self {
        Self {
            tls: None,
            pool: None,
            recorded: Some(response),
        }
    }
}
