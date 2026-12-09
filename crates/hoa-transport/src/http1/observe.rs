//! Observability events (RFC-0021, HOA-053).
//!
//! An event is a closed `Copy` set of sizes, statuses, failure kinds and certainties. No variant
//! can hold payload bytes, state, instructions, criteria or credentials, so no event can carry
//! them. With the `tracing` feature off, [`emit`] does nothing and no tracing crate is compiled.

use hoa_core::ExecutionCertainty;

use super::Failure;

/// One observable step of an exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The request body is ready to send: its size.
    RequestEncoded { bytes: usize },
    /// Response headers arrived: the status.
    ResponseHeadersReceived { status: u16 },
    /// A response passed `max_response_bytes`: the limit.
    ResourceLimitReached { limit: usize },
    /// The exchange returned a whole response: status and body size.
    RequestCompleted { status: u16, bytes: usize },
    /// The exchange failed: the failure kind, what it proved, and the status if headers arrived.
    RequestFailed {
        failure: Failure,
        certainty: ExecutionCertainty,
        status: Option<u16>,
    },
}

/// Hands the event to `tracing` at debug level under the target `hoa`.
#[cfg(feature = "tracing")]
pub(crate) fn emit(event: Event) {
    match event {
        Event::RequestEncoded { bytes } => tracing::debug!(target: "hoa", bytes, "RequestEncoded"),
        Event::ResponseHeadersReceived { status } => {
            tracing::debug!(target: "hoa", status, "ResponseHeadersReceived");
        }
        Event::ResourceLimitReached { limit } => {
            tracing::debug!(target: "hoa", limit, "ResourceLimitReached");
        }
        Event::RequestCompleted { status, bytes } => {
            tracing::debug!(target: "hoa", status, bytes, "RequestCompleted");
        }
        Event::RequestFailed {
            failure,
            certainty,
            status,
        } => tracing::debug!(
            target: "hoa",
            failure = ?failure,
            certainty = certainty.name(),
            status = ?status,
            "RequestFailed"
        ),
    }
}

/// Without the `tracing` feature an event goes nowhere.
#[cfg(not(feature = "tracing"))]
pub(crate) const fn emit(_event: Event) {}
