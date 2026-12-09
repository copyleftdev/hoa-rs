//! A2A 1.0 client operations over the HOA transport (RFC-0007, RFC-0008).
//!
//! [`version`] picks the interface a call uses from the Agent Card and holds the version HOA
//! sends. [`A2aClient::send`] posts one JSON-RPC request with `A2A-Version: 1.0` and returns the
//! response body, or an [`A2aError`] mapped by RFC-0013; it never resends, with another version
//! or without the header (HOA-019). [`feed`] turns a streaming response into deliveries, every
//! event in the order received (HOA-024). [`A2aClient::call`] and [`A2aClient::stream`] run
//! any operation of the table by name, validating params before sending and the reply after
//! (HOA-020). [`card`] verifies Agent Card signatures, reporting `verified`, never trusted
//! (HOA-051).
//!
//! # Example
//!
//! A call is made with [`A2aClient::new`] from a `hoa_transport::http1::Connector`, the target
//! the card names, and the caller's own limits. The pieces it builds on run without a network:
//! picking the card's 1.0 JSON-RPC interface, and the feed that reports a resent event instead of
//! silently merging it.
//!
//! ```
//! use core::num::NonZeroUsize;
//!
//! use hoa_a2a_client::feed::{EventFeed, FeedLimits};
//! use hoa_a2a_client::version::{Binding, select_interface};
//! use hoa_a2a_types::wire::A2aObject;
//! use hoa_codec::sse::SseLimits;
//! use hoa_core::ResourceLimits;
//!
//! let json = ResourceLimits::JEV_REQUEST; // the caller's bounds
//! let card = A2aObject::decode("AgentCard", br#"{"name":"a","description":"d","version":"1",
//!     "capabilities":{"streaming":true},"defaultInputModes":[],"defaultOutputModes":[],
//!     "skills":[],"supportedInterfaces":[{"url":"https://agent.test/a2a",
//!     "protocolBinding":"JSONRPC","protocolVersion":"1.0"}]}"#, json)
//!     .map_err(|e| e.code.name())?;
//! assert_eq!(select_interface(&card, Binding::JsonRpc), Some("https://agent.test/a2a"));
//!
//! let limits = FeedLimits {
//!     sse: SseLimits { max_event_bytes: 4096, max_stream_buffer_bytes: 4096 },
//!     json,
//!     max_events: NonZeroUsize::MIN.saturating_add(15),
//! };
//! let event = b"data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"task\":{\"id\":\"t1\",\
//!     \"contextId\":\"c1\",\"status\":{\"state\":\"TASK_STATE_WORKING\"}}}}\n\n";
//! let mut feed = EventFeed::new(limits);
//! let mut out = Vec::new();
//! feed.feed(event, &mut out).map_err(|_| "feed refused")?;
//! feed.feed(event, &mut out).map_err(|_| "feed refused")?; // the same event again
//! assert_eq!(out.len(), 2); // both delivered, in order
//! assert_eq!((out[0].problem, out[1].duplicate_of), (None, Some(0)));
//! # Ok::<(), Box<dyn core::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use core::sync::atomic::AtomicU64;

use hoa_core::json::{self, Value};
use hoa_core::{ErrorKind, ExecutionCertainty, ResourceLimits};
use hoa_transport::credentials::Credentials;
use hoa_transport::error_map::{self, RawCode, Source};
use hoa_transport::http1::{Connector, Failure, HttpError, Limits, Method, Outgoing, Target};

pub mod card;
pub mod feed;
mod operation;
pub mod version;

pub use operation::{Answer, reply_result};

/// A failed call. Nothing in it reveals the credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2aError {
    /// The HOA error kind.
    pub kind: ErrorKind,
    /// What the attempt proved about execution.
    pub certainty: ExecutionCertainty,
    /// The HTTP status, if headers arrived.
    pub status: Option<u16>,
    /// The JSON-RPC error code, if the body carried one.
    pub code: Option<i32>,
    /// The transport failure, if that is what ended it.
    pub failure: Option<Failure>,
    /// Response bytes received, exactly, never more than `max_response_bytes`.
    pub raw: Box<[u8]>,
}

/// An A2A JSON-RPC client for one interface. Its `Debug` output never shows the credentials.
#[derive(Debug)]
pub struct A2aClient {
    connector: Connector,
    target: Target,
    credentials: Option<Credentials>,
    limits: Limits,
    next_id: AtomicU64,
}

pub(crate) const fn transport_kind(failure: Failure) -> ErrorKind {
    match failure {
        Failure::InvalidTarget => ErrorKind::Validation,
        Failure::Connect | Failure::Tls | Failure::Protocol => ErrorKind::Transport,
        Failure::Timeout(_) => ErrorKind::DeadlineExceeded,
        Failure::ResponseTooLarge { .. } => ErrorKind::ResourceExhausted,
    }
}

pub(crate) fn failed(e: HttpError) -> A2aError {
    A2aError {
        kind: transport_kind(e.failure),
        certainty: e.certainty,
        status: e.status,
        code: None,
        failure: Some(e.failure),
        raw: e.partial.into_boxed_slice(),
    }
}

/// The JSON-RPC error code of a response body, when it has an integral one in range.
fn error_code(body: &[u8], max_bytes: usize) -> Option<i32> {
    let limits = ResourceLimits {
        max_bytes,
        ..ResourceLimits::JEV_REQUEST
    };
    let Ok(Value::Object(document)) = json::decode(body, limits) else {
        return None;
    };
    let Some(Value::Object(error)) = document.get("error") else {
        return None;
    };
    let Some(Value::Number(code)) = error.get("code") else {
        return None;
    };
    code.text().parse::<i32>().ok()
}

/// The row a JSON-RPC error code maps to: A2A's codes first, then JSON-RPC's own.
fn mapped(code: i32) -> (ErrorKind, ExecutionCertainty) {
    let raw = RawCode::JsonRpc(code);
    let row =
        error_map::lookup(Source::A2a, raw).or_else(|| error_map::lookup(Source::JsonRpc, raw));
    row.map_or((ErrorKind::Remote, ExecutionCertainty::Unknown), |r| {
        (r.kind, r.certainty)
    })
}

impl A2aClient {
    /// A client for the interface at `target`, which [`version::select_interface`] chose.
    #[must_use]
    pub const fn new(
        connector: Connector,
        target: Target,
        credentials: Option<Credentials>,
        limits: Limits,
    ) -> Self {
        Self {
            connector,
            target,
            credentials,
            limits,
            next_id: AtomicU64::new(1),
        }
    }

    /// Posts one JSON-RPC request, exactly as given, with `A2A-Version: 1.0`.
    ///
    /// # Errors
    /// A transport failure, an HTTP error status, or a JSON-RPC error (RFC-0013): a
    /// `VersionNotSupportedError` is `UnsupportedVersion`. Nothing is ever resent.
    pub async fn send(&self, request: &[u8]) -> Result<Box<[u8]>, A2aError> {
        let headers = [(version::VERSION_HEADER, version::VERSION)];
        let out = Outgoing {
            method: Method::Post,
            target: &self.target,
            body: request,
            content_type: Some("application/json"),
            credentials: self.credentials.as_ref(),
            headers: &headers,
        };
        let got = self
            .connector
            .exchange(out, self.limits)
            .await
            .map_err(failed)?;
        let code = error_code(&got.body, self.limits.max_response_bytes.get());
        let (kind, certainty) = match (got.status, code) {
            (200, None) => return Ok(got.body.into_boxed_slice()),
            (_, Some(code)) => mapped(code),
            (status, None) => (
                error_map::to_error(Source::A2aHttp, RawCode::Http(status)).kind,
                ExecutionCertainty::Unknown,
            ),
        };
        Err(A2aError {
            kind,
            certainty,
            status: Some(got.status),
            code,
            failure: None,
            raw: got.body.into_boxed_slice(),
        })
    }
}
