//! `InferenceClientAdapter` (RFC-0014): sends a Jev request to an A2A agent inside an
//! inference envelope, and reads the result artifact out of the reply.
//!
//! The request is validated first, as `JevClient::infer` does, so a refused request is never
//! sent. The envelope's `payload` is the request document as given, members in wire order.

use alloc::boxed::Box;
use alloc::vec::Vec;

use hoa_a2a_client::{A2aClient, A2aError, Answer};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Value};
use hoa_jev_types::{Refusal, RequestOptions, validate_request};

use crate::InteropError;
use crate::artifact::{self, ARTIFACT_NAME, Decoded};
use crate::envelope::REQUEST_SCHEMA;

/// Why an inference through an agent did not give a result artifact.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// The Jev request broke the contract and was not sent.
    Request(Box<Refusal>),
    /// The A2A call failed.
    A2a(Box<A2aError>),
    /// The reply holds no result artifact for this request id.
    NoArtifact,
    /// The result artifact could not be read.
    Artifact(InteropError),
}

/// A client that asks an A2A agent for Jev inferences.
#[derive(Debug)]
pub struct InferenceClientAdapter {
    client: A2aClient,
    options: RequestOptions,
}

fn quoted(text: &str, out: &mut Vec<u8>) {
    json::write_string(text, out);
}

fn params(request_id: &str, message_id: &str, payload: &Value) -> Vec<u8> {
    let mut out = br#"{"message":{"messageId":"#.to_vec();
    quoted(message_id, &mut out);
    out.extend_from_slice(br#","role":"ROLE_USER","parts":[{"data":{"schema":"#);
    quoted(REQUEST_SCHEMA, &mut out);
    out.extend_from_slice(br#","request_id":"#);
    quoted(request_id, &mut out);
    out.extend_from_slice(br#","payload":"#);
    out.extend_from_slice(&json::encode(payload));
    out.extend_from_slice(br#"},"mediaType":"application/json"}]}}"#);
    out
}

/// The result artifact for `request_id` in a `SendMessageResponse`.
fn find(reply: &A2aObject, request_id: &str) -> Result<Decoded, CallError> {
    let Value::Object(reply) = reply.document() else {
        return Err(CallError::NoArtifact);
    };
    let Some(Value::Object(task)) = reply.get("task") else {
        return Err(CallError::NoArtifact);
    };
    let Some(Value::Array(artifacts)) = task.get("artifacts") else {
        return Err(CallError::NoArtifact);
    };
    let ours = artifacts.iter().find(|a| {
        let Value::Object(a) = a else { return false };
        matches!(a.get("artifactId"), Some(Value::String(id)) if &**id == request_id)
            && matches!(a.get("name"), Some(Value::String(n)) if &**n == ARTIFACT_NAME)
    });
    let ours = ours.ok_or(CallError::NoArtifact)?;
    let object = A2aObject::from_value("Artifact", ours.clone())
        .map_err(|_| CallError::Artifact(InteropError::ArtifactShape))?;
    artifact::decode(&object).map_err(CallError::Artifact)
}

impl InferenceClientAdapter {
    /// An adapter over `client`, validating requests with `options`.
    #[must_use]
    pub const fn new(client: A2aClient, options: RequestOptions) -> Self {
        Self { client, options }
    }

    /// Sends `request` (a Jev request document) as envelope `request_id` in message
    /// `message_id`, and returns the result the agent answered with.
    ///
    /// # Errors
    /// [`CallError`]: the request refused before sending, the A2A call failed, or the reply
    /// holds no readable result artifact for `request_id`.
    pub async fn infer(
        &self,
        request_id: &str,
        message_id: &str,
        request: &[u8],
    ) -> Result<Decoded, CallError> {
        let _valid =
            validate_request(request, self.options).map_err(|r| CallError::Request(Box::new(r)))?;
        let payload = json::decode(request, hoa_core::ResourceLimits::JEV_REQUEST)
            .map_err(|e| CallError::Request(Box::new(e.into())))?;
        let raw = params(request_id, message_id, &payload);
        let object = A2aObject::decode("SendMessageRequest", &raw, artifact::limits())
            .map_err(|_| CallError::Artifact(InteropError::EnvelopeShape))?;
        match self.client.call("SendMessage", &object).await {
            Ok(Answer::Object(reply)) => find(&reply, request_id),
            Ok(Answer::Empty) => Err(CallError::NoArtifact),
            Err(e) => Err(CallError::A2a(Box::new(e))),
        }
    }
}
