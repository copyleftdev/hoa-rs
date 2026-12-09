//! The inference envelope (RFC-0014, "Finding the envelope"): a `data` part whose value names
//! [`REQUEST_SCHEMA`], as `tools/ref/interop.py` `find_envelope`.

use alloc::boxed::Box;
use alloc::vec::Vec;

use hoa_core::json::{self, Object, Value};

use crate::{InteropError, NAMESPACE};

/// The envelope's identifier, pinned by `schemas/v1/interop-envelope.json` (OQ-07 open).
pub const REQUEST_SCHEMA: &str = "urn:hoa:jev:inference-request:1";

const ENVELOPE_KEYS: [&str; 3] = ["schema", "request_id", "payload"];
const PAYLOAD_KEYS: [&str; 4] = ["model", "state", "questions", "assets"];

/// A consumer's inference request, taken from its envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// The consumer's `request_id`, for correlation.
    pub request_id: Box<str>,
    /// The `payload`, encoded compactly in wire order: the Jev request to validate and send.
    pub request: Vec<u8>,
}

fn string<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    match object.get(key) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

fn envelope(data: &Object) -> Result<Envelope, InteropError> {
    let known = data.iter().all(|(k, _)| ENVELOPE_KEYS.contains(&k));
    let request_id = string(data, "request_id").filter(|r| !r.is_empty());
    let payload = match data.get("payload") {
        Some(Value::Object(p)) if p.iter().all(|(k, _)| PAYLOAD_KEYS.contains(&k)) => p,
        _ => return Err(InteropError::EnvelopeShape),
    };
    match request_id {
        Some(id) if known => Ok(Envelope {
            request_id: id.into(),
            request: json::encode(&Value::Object(payload.clone())),
        }),
        _ => Err(InteropError::EnvelopeShape),
    }
}

/// The envelope among a message's `parts`, `None` when it has none (HOA-037).
///
/// # Errors
/// [`InteropError::UnsupportedVersion`] for another identifier in HOA's namespace (HOA-039),
/// [`InteropError::EnvelopeDuplicate`] for a second envelope, and
/// [`InteropError::EnvelopeShape`] for one that breaks its schema.
pub fn find(message: &Object) -> Result<Option<Envelope>, InteropError> {
    let Some(Value::Array(parts)) = message.get("parts") else {
        return Ok(None);
    };
    let mut found = None;
    for part in parts {
        let Value::Object(part) = part else { continue };
        let Some(Value::Object(data)) = part.get("data") else {
            continue;
        };
        let Some(schema) = string(data, "schema") else {
            continue;
        };
        if schema == REQUEST_SCHEMA {
            if found.is_some() {
                return Err(InteropError::EnvelopeDuplicate);
            }
            found = Some(envelope(data)?);
        } else if schema.starts_with(NAMESPACE) {
            return Err(InteropError::UnsupportedVersion(schema.into()));
        }
    }
    Ok(found)
}
