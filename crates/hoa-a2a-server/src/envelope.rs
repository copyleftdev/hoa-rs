//! JSON-RPC response bodies (§9.4, §9.5), written around `hoa_core::json::encode` output.

use alloc::vec::Vec;

use hoa_a2a_types::operations::ErrorCode;
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Value};

use crate::{Body, Response};

const JSON: &str = "application/json";
pub(crate) const EVENTS: &str = "text/event-stream";

/// The standard message for a code (§9.5), or its error name.
const fn message(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::JsonParse => "Invalid JSON payload",
        ErrorCode::InvalidRequest => "Request payload validation error",
        ErrorCode::MethodNotFound => "Method not found",
        ErrorCode::InvalidParams => "Invalid parameters",
        ErrorCode::Internal => "Internal error",
        other => other.name(),
    }
}

fn envelope(id: &Value, member: &str, inner: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(&b"{\"jsonrpc\":\"2.0\",\"id\":"[..]);
    out.extend_from_slice(&json::encode(id));
    out.extend_from_slice(b",\"");
    out.extend_from_slice(member.as_bytes());
    out.extend_from_slice(b"\":");
    out.extend_from_slice(inner);
    out.push(b'}');
    out
}

pub(crate) fn error_body(id: &Value, code: ErrorCode) -> Response {
    let inner = alloc::format!(
        "{{\"code\":{},\"message\":\"{}\"}}",
        code.code(),
        message(code)
    );
    Response {
        content_type: JSON,
        body: Body::Whole(envelope(id, "error", inner.as_bytes())),
    }
}

pub(crate) fn result_body(id: &Value, result: &[u8]) -> Response {
    Response {
        content_type: JSON,
        body: Body::Whole(envelope(id, "result", result)),
    }
}

/// One `data:` event per item; encoded JSON holds no raw line break, so each is one line.
pub(crate) fn stream_body(id: &Value, items: &[A2aObject]) -> Response {
    let mut body = Vec::new();
    for item in items {
        body.extend_from_slice(&event_frame(id, item));
    }
    Response {
        content_type: EVENTS,
        body: Body::Whole(body),
    }
}

fn frame(inner: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(&b"data: "[..]);
    out.extend_from_slice(inner);
    out.extend_from_slice(b"\n\n");
    out
}

/// One `data:` event holding `item` as a result.
pub(crate) fn event_frame(id: &Value, item: &A2aObject) -> Vec<u8> {
    frame(&envelope(id, "result", &json::encode(item.document())))
}

/// One `data:` event holding an error.
pub(crate) fn error_frame(id: &Value, code: ErrorCode) -> Vec<u8> {
    match error_body(id, code).body {
        Body::Whole(bytes) => frame(&bytes),
        Body::Events(_) => Vec::new(),
    }
}
