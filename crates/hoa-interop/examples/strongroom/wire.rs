//! JSON and A2A plumbing the agents share: quoting, field access, JSON-RPC requests, and the
//! client side of a streamed reply.

use core::fmt::Write as _;
use core::num::NonZeroUsize;

use hoa_a2a_client::feed::{Delivery, EventFeed, FeedLimits};
use hoa_a2a_server::{Capabilities, Handler, dispatch};
use hoa_a2a_types::stream::{StreamCheck, StreamOutcome, item_of};
use hoa_codec::sse::SseLimits;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};
use hoa_interop::artifact;

/// Every agent here streams; none pushes notifications or has an extended card.
pub(crate) const CAPS: Capabilities = Capabilities {
    streaming: true,
    push_notifications: false,
    extended_agent_card: false,
};

/// `text` as a JSON string literal.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _written = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(o) => Some(o),
        _ => None,
    }
}

pub(crate) fn text<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    match object.get(key) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

pub(crate) fn array<'a>(object: &'a Object, key: &str) -> &'a [Value] {
    match object.get(key) {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

/// The value as JSON text.
pub(crate) fn encoded(value: &Value) -> String {
    String::from_utf8_lossy(&json::encode(value)).into_owned()
}

/// The JSON-RPC request for `method` carrying `data` as its one data part.
pub(crate) fn rpc(method: &str, message_id: &str, data: &str) -> Vec<u8> {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{{\"message\":{{\"messageId\":{},\
         \"role\":\"ROLE_USER\",\"parts\":[{{\"data\":{data},\"mediaType\":\"application/json\"}}]}}}}}}",
        quoted(message_id)
    )
    .into_bytes()
}

/// A `SendMessage` that answers task `task_id`, carrying `data` as its one data part.
pub(crate) fn rpc_on(task_id: &str, message_id: &str, data: &str) -> Vec<u8> {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"SendMessage\",\"params\":{{\"message\":{{\"messageId\":{},\
         \"taskId\":{},\"role\":\"ROLE_USER\",\"parts\":[{{\"data\":{data},\"mediaType\":\"application/json\"}}]}}}}}}",
        quoted(message_id),
        quoted(task_id)
    )
    .into_bytes()
}

/// Sends a `SendMessage` and returns the reply's task.
pub(crate) async fn send<H: Handler>(agent: &H, body: &[u8]) -> Result<Object, String> {
    let reply = dispatch(agent, CAPS, Some("1.0"), body, artifact::limits()).await;
    let raw = reply
        .body
        .whole()
        .ok_or("expected one reply, got a stream")?;
    let Value::Object(envelope) =
        json::decode(raw, artifact::limits()).map_err(|e| format!("{e:?}"))?
    else {
        return Err("reply is not an object".into());
    };
    if let Some(error) = envelope.get("error") {
        return Err(format!("refused: {}", encoded(error)));
    }
    match envelope
        .get("result")
        .and_then(object)
        .and_then(|r| r.get("task"))
    {
        Some(Value::Object(task)) => Ok(task.clone()),
        _ => Err("the reply carries no task".into()),
    }
}

/// A task's state, from its `status`.
pub(crate) fn state_of(task: &Object) -> String {
    task.get("status")
        .and_then(object)
        .and_then(|s| text(s, "state"))
        .unwrap_or("")
        .to_owned()
}

/// Sends a `SendStreamingMessage` to `agent` and returns each event's `result`, after checking
/// the whole stream with `EventFeed` (SSE framing, duplicates, bounds) and `StreamCheck` (A2A's
/// stream rules, ending complete).
pub(crate) async fn stream<H: Handler>(agent: &H, body: &[u8]) -> Result<Vec<Object>, String> {
    let reply = dispatch(agent, CAPS, Some("1.0"), body, artifact::limits()).await;
    let raw = reply.body.whole().ok_or("the stream came back unframed")?;
    let limits = FeedLimits {
        sse: SseLimits {
            max_event_bytes: 1 << 20,
            max_stream_buffer_bytes: 1 << 20,
        },
        json: ResourceLimits::JEV_REQUEST,
        max_events: NonZeroUsize::new(64).unwrap_or(NonZeroUsize::MIN),
    };
    let mut deliveries: Vec<Delivery> = Vec::new();
    EventFeed::new(limits)
        .feed(raw, &mut deliveries)
        .map_err(|e| format!("stream: {e:?}"))?;
    let mut check = StreamCheck::new();
    let mut results = Vec::new();
    for d in &deliveries {
        if let Some(problem) = &d.problem {
            return Err(format!("stream event {} refused: {problem:?}", d.index));
        }
        let envelope =
            json::decode(d.data.as_bytes(), artifact::limits()).map_err(|e| format!("{e:?}"))?;
        let result = object(&envelope)
            .and_then(|e| e.get("result"))
            .ok_or("stream event has no result")?;
        check
            .push(item_of(result).ok_or("unknown stream item")?)
            .map_err(|c| format!("stream rule: {c:?}"))?;
        results.extend(object(result).cloned());
    }
    match check.close() {
        Ok(StreamOutcome::Complete) => Ok(results),
        other => Err(format!("the stream ended as {other:?}")),
    }
}
