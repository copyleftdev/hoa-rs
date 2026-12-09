//! The HTTP/1.1 adapter (RFC-0009), behind the `http1` feature: tokio sockets, hyper's HTTP/1.1
//! client connection and rustls. The consumer supplies the TLS configuration; HOA ships no root
//! store and makes no trust decision (RFC-0020).
//!
//! - **No background work (HOA-001).** The connection is driven inside the caller's own future;
//!   nothing is spawned, so dropping the future stops everything.
//! - **Timeouts (HOA-026).** Every phase is bounded by a [`Timer`](crate::timeout::Timer) on a
//!   millisecond clock: connect, TLS, response header, total, and stream idle between body
//!   frames.
//! - **Response size (HOA-029).** A declared `Content-Length` over the limit is refused before
//!   the body is read, and a body is refused as soon as its bytes pass the limit. The rest is
//!   never buffered.
//! - **Certainty (RFC-0011).** A failure before the request reaches hyper is `NotTransmitted`;
//!   any later failure is `Unknown`, because bytes may have been written.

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
mod observe;
#[cfg(feature = "recorded")]
mod recorded;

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
    /// Further headers, each sent as given, such as `A2A-Version` (RFC-0007). A name or value
    /// HTTP refuses fails the exchange as `InvalidTarget` before anything is sent.
    pub headers: &'a [(&'static str, &'a str)],
}

/// Bounds for one exchange. Timeouts are in milliseconds. None has a default (RFC-0012).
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
    #[cfg(feature = "recorded")]
    recorded: Option<Arc<[u8]>>,
}

impl Connector {
    /// Plain HTTP only.
    #[must_use]
    pub const fn plain() -> Self {
        Self {
            tls: None,
            #[cfg(feature = "recorded")]
            recorded: None,
        }
    }

    /// HTTPS with the consumer's TLS configuration; HOA adds no root and changes no setting.
    #[must_use]
    pub const fn tls(config: Arc<rustls::ClientConfig>) -> Self {
        Self {
            tls: Some(config),
            #[cfg(feature = "recorded")]
            recorded: None,
        }
    }

    /// No socket: every exchange writes its request into memory and reads `response`, one
    /// complete recorded HTTP/1.1 response, whatever the target (RFC-0019, HOA-049). For
    /// local-overhead benchmarks and tests; feature `recorded`.
    #[cfg(feature = "recorded")]
    #[must_use]
    pub const fn recorded(response: Arc<[u8]>) -> Self {
        Self {
            tls: None,
            recorded: Some(response),
        }
    }
}
