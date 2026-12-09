//! The result artifact (RFC-0014, "The result artifact"): what the Jev client returned, as one
//! A2A `Artifact` whose `data` part names [`RESULT_SCHEMA`], as `tools/ref/interop.py`
//! `encode_ok`, `encode_error` and `decode`.
//!
//! An answered result carries the Jev response document as received: members in wire order,
//! numbers as their wire text, so every probability, both models and `usage` come back bit for
//! bit (HOA-038). A failed one carries the [`JevError`]'s kind, certainty, status,
//! `Retry-After`, refusal code, returned model, usage and body bytes.

use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;

use hoa_a2a_types::wire::A2aObject;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};
use hoa_jev_client::JevError;
use hoa_jev_types::{Request, Response, ResponseRefusal, validate_response};

use crate::{InteropError, b64};

/// The result document's identifier (`schemas/v1/interop-result.json`).
pub const RESULT_SCHEMA: &str = "urn:hoa:jev:inference-result:1";
/// The artifact's `name`.
pub const ARTIFACT_NAME: &str = "jev-inference-result";

/// Levels an artifact adds above the response it carries: the artifact, `parts`, the part,
/// `data` (RFC-0014; numbers.md).
const WRAPPING_DEPTH: usize = 4;

/// Bounds for an artifact: a Jev document's, with room for the wrapping.
#[must_use]
pub const fn limits() -> ResourceLimits {
    let jev = ResourceLimits::JEV_REQUEST;
    ResourceLimits {
        max_depth: jev.max_depth + WRAPPING_DEPTH,
        ..jev
    }
}

/// What an artifact says happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The Jev response, compact and in wire order, to validate against its request.
    Answered(Vec<u8>),
    /// The error fields, as the artifact holds them.
    Failed(Object),
}

/// A decoded result artifact.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// The envelope's `request_id`.
    pub request_id: Box<str>,
    /// The selector the request named, when the request validated.
    pub requested_model: Option<Box<str>>,
    /// The response or the error.
    pub outcome: Outcome,
}

impl Decoded {
    /// The response, validated against the request it answers, or `None` for a failed result.
    ///
    /// # Errors
    /// The contract's refusal if the carried response does not answer `request`.
    pub fn response(
        &self,
        request: &Request,
        max_bytes: usize,
    ) -> Option<Result<Response, ResponseRefusal>> {
        match &self.outcome {
            Outcome::Answered(raw) => Some(validate_response(request, raw.clone(), max_bytes)),
            Outcome::Failed(_) => None,
        }
    }
}

fn text(value: &str, out: &mut Vec<u8>) {
    json::write_string(value, out);
}

fn member(out: &mut Vec<u8>, key: &str, value: &str) {
    out.push(b',');
    text(key, out);
    out.push(b':');
    text(value, out);
}

fn head(request_id: &str, requested: Option<&str>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(br#"{"artifactId":"#);
    text(request_id, &mut out);
    member(&mut out, "name", ARTIFACT_NAME);
    out.extend_from_slice(br#","parts":[{"data":{"schema":"#);
    text(RESULT_SCHEMA, &mut out);
    member(&mut out, "request_id", request_id);
    if let Some(model) = requested {
        member(&mut out, "requested_model", model);
    }
    out
}

fn finish(mut out: Vec<u8>) -> Result<A2aObject, InteropError> {
    out.extend_from_slice(br#"},"mediaType":"application/json"}]}"#);
    A2aObject::decode("Artifact", &out, limits()).map_err(|_| InteropError::ArtifactShape)
}

fn answered(request_id: &str, response: &Response) -> Result<A2aObject, InteropError> {
    let limits = ResourceLimits {
        max_bytes: response.raw().len(),
        ..ResourceLimits::JEV_REQUEST
    };
    let document = json::decode(response.raw(), limits).map_err(|_| InteropError::ArtifactShape)?;
    let mut out = head(request_id, Some(response.requested().as_str()));
    out.extend_from_slice(br#","response":"#);
    out.extend_from_slice(&json::encode(&document));
    finish(out)
}

fn failed(request_id: &str, error: &JevError) -> Result<A2aObject, InteropError> {
    let mut out = head(request_id, error.requested.as_ref().map(|m| m.as_str()));
    out.extend_from_slice(br#","error":{"kind":"#);
    text(error.kind.name(), &mut out);
    member(&mut out, "certainty", error.certainty.name());
    if let Some(status) = error.status {
        out.extend_from_slice(format!(r#","status":{status}"#).as_bytes());
    }
    if let Some(retry) = &error.retry_after {
        member(&mut out, "retry_after", retry);
    }
    if let Some(refusal) = &error.refusal {
        member(&mut out, "refusal", refusal.code.name());
    }
    if let Some(model) = &error.model {
        member(&mut out, "model", model.as_str());
    }
    if let Some(usage) = &error.usage {
        out.extend_from_slice(br#","usage":"#);
        out.extend_from_slice(&json::encode(&Value::Object((**usage).clone())));
    }
    member(&mut out, "body", &b64::encode(&error.raw));
    out.push(b'}');
    finish(out)
}

/// The result artifact for what [`hoa_jev_client::JevClient::infer`] returned.
///
/// # Errors
/// [`InteropError::ArtifactShape`] if the artifact would not be a valid A2A `Artifact`, which
/// a validated response or a client error never causes.
pub fn encode(
    request_id: &str,
    outcome: &Result<Response, JevError>,
) -> Result<A2aObject, InteropError> {
    match outcome {
        Ok(response) => answered(request_id, response),
        Err(error) => failed(request_id, error),
    }
}

fn string(object: &Object, key: &str) -> Option<Box<str>> {
    match object.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// The result an artifact carries.
///
/// # Errors
/// [`InteropError::UnsupportedVersion`] for a result document with any other identifier
/// (HOA-039), [`InteropError::ArtifactShape`] for anything else that is not a result artifact.
pub fn decode(artifact: &A2aObject) -> Result<Decoded, InteropError> {
    let Value::Object(document) = artifact.document() else {
        return Err(InteropError::ArtifactShape);
    };
    let result = match document.get("parts") {
        Some(Value::Array(parts)) if parts.len() == 1 => match parts.first() {
            Some(Value::Object(part)) => match part.get("data") {
                Some(Value::Object(data)) => data,
                _ => return Err(InteropError::ArtifactShape),
            },
            _ => return Err(InteropError::ArtifactShape),
        },
        _ => return Err(InteropError::ArtifactShape),
    };
    match string(result, "schema") {
        Some(s) if &*s == RESULT_SCHEMA => {}
        Some(s) => return Err(InteropError::UnsupportedVersion(s)),
        None => return Err(InteropError::ArtifactShape),
    }
    let outcome = match (result.get("response"), result.get("error")) {
        (Some(response), None) => Outcome::Answered(json::encode(response)),
        (None, Some(Value::Object(error))) => Outcome::Failed(error.clone()),
        _ => return Err(InteropError::ArtifactShape),
    };
    Ok(Decoded {
        request_id: string(result, "request_id").ok_or(InteropError::ArtifactShape)?,
        requested_model: string(result, "requested_model"),
        outcome,
    })
}

/// The body bytes a failed result carries.
#[must_use]
pub fn error_body(error: &Object) -> Option<Vec<u8>> {
    match error.get("body") {
        Some(Value::String(s)) => b64::decode(s),
        _ => None,
    }
}
