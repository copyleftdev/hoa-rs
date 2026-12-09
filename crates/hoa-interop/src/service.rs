//! `InferenceServiceAdapter` (RFC-0014): an `hoa-a2a-server` handler that runs a consumer's
//! inference envelope on Jev and answers with the result artifact.
//!
//! The adapter keeps no tasks: each `SendMessage` (or `SendStreamingMessage`) is answered once,
//! and every other operation is `UnsupportedOperation`.
//! - **No envelope.** It answers with an agent `Message` saying so, and makes no Jev call
//!   (HOA-037): it never builds a request from the consumer's text.
//! - **An envelope.** It calls Jev once and answers with a `Task`. The task is
//!   `TASK_STATE_COMPLETED` when Jev answered, `TASK_STATE_FAILED` when it did not, and carries
//!   the result artifact either way (HOA-038).
//! - **A refused envelope** (`UnsupportedVersion`, a second envelope, a broken shape) is
//!   `InvalidParams`: the request is malformed for this agent, and the A2A error for a
//!   protocol version (`VersionNotSupported`) is not about envelopes.
//! - **A message for an existing task** is `TaskNotFound`, since the adapter keeps none.
//!
//! Dropping the handler's future drops the Jev call, which is cancellation-safe at every await
//! point (`tools/cancel_check.py`), so local cancellation propagates as far as the binding
//! allows.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::future::Future;
use core::sync::atomic::{AtomicU64, Ordering};

use hoa_a2a_server::{Answer, Handler};
use hoa_a2a_types::operations::{ErrorCode, Operation};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Object, Value};
use hoa_jev_client::JevClient;
use hoa_jev_types::RequestOptions;

use crate::{artifact, envelope};

/// What the adapter says to a message with no envelope.
pub const NO_ENVELOPE: &str = "no inference envelope: no Jev call was made";

/// An A2A handler that turns inference envelopes into Jev calls.
#[derive(Debug)]
pub struct InferenceServiceAdapter {
    jev: JevClient,
    options: RequestOptions,
    next: AtomicU64,
}

fn quoted(text: &str) -> String {
    let mut out = Vec::new();
    json::write_string(text, &mut out);
    String::from_utf8(out).unwrap_or_default()
}

/// A string member under its JSON name or its proto name (§5.7).
fn member<'a>(object: &'a Object, json: &str, proto: &str) -> Option<&'a str> {
    match object.get(json).or_else(|| object.get(proto)) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

impl InferenceServiceAdapter {
    /// An adapter that sends every envelope's request through `jev` with `options`.
    #[must_use]
    pub const fn new(jev: JevClient, options: RequestOptions) -> Self {
        Self {
            jev,
            options,
            next: AtomicU64::new(1),
        }
    }

    /// The reply's member: `"message":{…}` or `"task":{…}`.
    async fn reply(&self, params: &A2aObject) -> Result<String, ErrorCode> {
        let Value::Object(request) = params.document() else {
            return Err(ErrorCode::InvalidParams);
        };
        let Some(Value::Object(message)) = request.get("message") else {
            return Err(ErrorCode::InvalidParams);
        };
        if member(message, "taskId", "task_id").is_some() {
            return Err(ErrorCode::TaskNotFound);
        }
        let found = envelope::find(message).map_err(|_| ErrorCode::InvalidParams)?;
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let context = member(message, "contextId", "context_id")
            .map_or_else(|| quoted(&format!("hoa-interop-context-{n}")), quoted);
        let Some(envelope) = found else {
            return Ok(format!(
                r#""message":{{"messageId":"hoa-interop-message-{n}","role":"ROLE_AGENT","parts":[{{"text":{}}}],"contextId":{context}}}"#,
                quoted(NO_ENVELOPE)
            ));
        };
        let outcome = self.jev.infer(&envelope.request, self.options).await;
        let made =
            artifact::encode(&envelope.request_id, &outcome).map_err(|_| ErrorCode::Internal)?;
        let state = if outcome.is_ok() {
            "TASK_STATE_COMPLETED"
        } else {
            "TASK_STATE_FAILED"
        };
        let artifact = String::from_utf8(made.encode()).map_err(|_| ErrorCode::Internal)?;
        Ok(format!(
            r#""task":{{"id":"hoa-interop-task-{n}","contextId":{context},"status":{{"state":"{state}"}},"artifacts":[{artifact}]}}"#
        ))
    }

    async fn route(&self, rpc: &str, params: A2aObject) -> Result<Answer, ErrorCode> {
        let (message, streaming) = match rpc {
            "SendMessage" => ("SendMessageResponse", false),
            "SendStreamingMessage" => ("StreamResponse", true),
            _ => return Err(ErrorCode::UnsupportedOperation),
        };
        let body = format!("{{{}}}", self.reply(&params).await?);
        let object = A2aObject::decode(message, body.as_bytes(), artifact::limits())
            .map_err(|_| ErrorCode::Internal)?;
        Ok(if streaming {
            Answer::Stream(alloc::vec![object])
        } else {
            Answer::Object(object)
        })
    }
}

impl Handler for InferenceServiceAdapter {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        self.route(op.rpc, params)
    }
}
