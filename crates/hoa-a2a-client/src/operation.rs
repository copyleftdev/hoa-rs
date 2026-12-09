//! Any operation of the table, by name (HOA-020).
//!
//! The params must be an object of the operation's request message, or nothing is sent. The
//! request is `{"jsonrpc":"2.0","id":N,"method":M,"params":P}` with a fresh `id` per call
//! (§9.3). A reply must carry the same `id` and a `result` of the operation's reply message;
//! a streaming reply is fed through [`EventFeed`], every event delivered.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use hoa_a2a_types::operations::{self, Operation, Reply};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Value};
use hoa_core::{ErrorKind, ExecutionCertainty, ResourceLimits};

use crate::feed::{Delivery, EventFeed, FeedLimits};
use crate::{A2aClient, A2aError};

/// What an operation answered with.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// One validated object of the reply message.
    Object(A2aObject),
    /// An empty object, for `google.protobuf.Empty`.
    Empty,
}

fn refused(kind: ErrorKind, certainty: ExecutionCertainty, raw: Box<[u8]>) -> A2aError {
    A2aError {
        kind,
        certainty,
        status: Some(200),
        code: None,
        failure: None,
        raw,
    }
}

fn not_sent() -> A2aError {
    A2aError {
        status: None,
        ..refused(
            ErrorKind::Validation,
            ExecutionCertainty::NotTransmitted,
            Box::new([]),
        )
    }
}

impl A2aClient {
    fn request(&self, op: &Operation, params: &A2aObject) -> Result<(u64, Vec<u8>), A2aError> {
        if params.message() != op.request {
            return Err(not_sent());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut out = alloc::format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{}\",\"params\":",
            op.jsonrpc
        )
        .into_bytes();
        out.extend_from_slice(&json::encode(params.document()));
        out.push(b'}');
        Ok((id, out))
    }

    /// Runs a unary operation, named by its proto RPC name.
    ///
    /// # Errors
    /// `Validation`/`NotTransmitted` for an unknown or streaming operation or params of the
    /// wrong message; any [`A2aClient::send`] error; `Protocol` for a reply without the
    /// request's `id` or a `result`; `Validation` for a result that is not the reply message.
    pub async fn call(&self, rpc: &str, params: &A2aObject) -> Result<Answer, A2aError> {
        let op = operations::by_rpc(rpc).ok_or_else(not_sent)?;
        if matches!(op.reply, Reply::Stream(_)) {
            return Err(not_sent());
        }
        let (id, request) = self.request(op, params)?;
        let raw = self.send(&request).await?;
        let result = reply_result(&raw, id, self.limits.max_response_bytes.get());
        let Some(result) = result else {
            return Err(refused(
                ErrorKind::Protocol,
                ExecutionCertainty::Unknown,
                raw,
            ));
        };
        let answer = match op.reply {
            Reply::Empty => {
                matches!(&result, Value::Object(o) if o.is_empty()).then_some(Answer::Empty)
            }
            Reply::Message(name) => A2aObject::from_value(name, result).ok().map(Answer::Object),
            Reply::Stream(_) => None,
        };
        answer.ok_or_else(|| refused(ErrorKind::Validation, ExecutionCertainty::Unknown, raw))
    }

    /// Runs a streaming operation and delivers every event of the reply in order (HOA-024).
    ///
    /// # Errors
    /// As [`A2aClient::call`] before the stream starts; `Protocol` if the stream's framing
    /// breaks `limits`.
    pub async fn stream(
        &self,
        rpc: &str,
        params: &A2aObject,
        limits: FeedLimits,
    ) -> Result<Vec<Delivery>, A2aError> {
        let op = operations::by_rpc(rpc).ok_or_else(not_sent)?;
        if !matches!(op.reply, Reply::Stream(_)) {
            return Err(not_sent());
        }
        let (_, request) = self.request(op, params)?;
        let raw = self.send(&request).await?;
        let mut feed = EventFeed::new(limits);
        let mut out = Vec::new();
        match feed.feed(&raw, &mut out) {
            Ok(()) => Ok(out),
            Err(_) => Err(refused(
                ErrorKind::Protocol,
                ExecutionCertainty::Unknown,
                raw,
            )),
        }
    }
}

/// The `result` of a JSON-RPC reply to the request numbered `sent` (§9.3). `None` when the reply
/// is not a JSON object HOA's decoder accepts within `max_bytes`, carries another `id` than the
/// one sent (a conflicting ID, RFC-0016), or has no `result`.
#[must_use]
pub fn reply_result(raw: &[u8], sent: u64, max_bytes: usize) -> Option<Value> {
    let limits = ResourceLimits {
        max_bytes,
        ..ResourceLimits::JEV_REQUEST
    };
    match json::decode(raw, limits) {
        Ok(Value::Object(reply)) if same_id(reply.get("id"), sent) => reply.get("result").cloned(),
        _ => None,
    }
}

/// Whether a reply's `id` is the request's number, exactly as sent.
fn same_id(id: Option<&Value>, sent: u64) -> bool {
    matches!(id, Some(Value::Number(n)) if n.text().parse::<u64>() == Ok(sent))
}
