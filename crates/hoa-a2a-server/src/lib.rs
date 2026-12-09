//! Embeddable A2A 1.0 JSON-RPC handlers; the consumer owns HTTP and persistence (RFC-0007).
//!
//! [`dispatch`] takes one request body and its `A2A-Version` header, and answers with the body
//! and content type to send. It checks, in order: the JSON (`-32700`), the request object
//! (`-32600`), the version (`-32009`, §3.6.2: an absent or empty header is 0.3), the method
//! (`-32601`), the capability gate (§3.3.4), and the params against the operation's request
//! message (`-32602`; absent params are an empty object). Only then does it call the
//! consumer's [`Handler`]. Whatever the handler returns is validated against the operation's
//! reply before it is sent; an invalid reply becomes `-32603` and is never sent (HOA-020).
//!
//! A streaming operation may answer whole ([`Answer::Stream`]) or live ([`Answer::Live`]): an
//! [`EventSource`] the response's [`Events`] drains one event at a time, as the handler makes
//! them (§3.1.2, §3.1.6). Each live event is checked before it is framed: it must be the
//! operation's stream message and keep the stream rules of `hoa_a2a_types::stream` (HOA-023).
//! The first that fails ends the stream with a `-32603` event in its place.
//!
//! # Example
//!
//! The consumer owns HTTP: it hands [`dispatch`] each request body and the `A2A-Version`
//! header, and sends back what it returns. Its [`Handler`] only ever sees valid requests, and
//! what it answers is checked before it is sent.
//!
//! ```
//! use core::future::{Future, ready};
//!
//! use hoa_a2a_server::{Answer, Capabilities, Handler, dispatch};
//! use hoa_a2a_types::operations::{ErrorCode, Operation};
//! use hoa_a2a_types::wire::A2aObject;
//! use hoa_core::ResourceLimits;
//!
//! struct Tasks;
//!
//! impl Handler for Tasks {
//!     fn handle(
//!         &self,
//!         op: &'static Operation,
//!         _params: A2aObject,
//!     ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
//!         let task = br#"{"id":"t1","contextId":"c1","status":{"state":"TASK_STATE_COMPLETED"}}"#;
//!         ready(match op.rpc {
//!             "GetTask" => A2aObject::decode("Task", task, ResourceLimits::JEV_REQUEST)
//!                 .map(Answer::Object)
//!                 .map_err(|_| ErrorCode::Internal),
//!             _ => Err(ErrorCode::UnsupportedOperation),
//!         })
//!     }
//! }
//!
//! let request = br#"{"jsonrpc":"2.0","id":1,"method":"GetTask","params":{"id":"t1"}}"#;
//! let runtime = tokio::runtime::Builder::new_current_thread().build()?;
//! let caps = Capabilities::default();
//! let limits = ResourceLimits::JEV_REQUEST; // the caller's bounds
//! let answered = runtime.block_on(dispatch(&Tasks, caps, Some("1.0"), request, limits));
//! assert_eq!(answered.content_type, "application/json");
//! let body = hoa_core::json::decode(answered.body.whole().unwrap_or_default(), limits)?;
//! let hoa_core::json::Value::Object(reply) = body else { unreachable!() };
//! assert!(reply.get("result").is_some() && reply.get("error").is_none());
//!
//! // No version header means A2A 0.3, which HOA does not speak: -32009, handler not called.
//! let old = runtime.block_on(dispatch(&Tasks, caps, None, request, limits));
//! assert!(String::from_utf8_lossy(old.body.whole().unwrap_or_default()).contains("-32009"));
//! # Ok::<(), Box<dyn core::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt;
use core::future::Future;
use core::task::{Context, Poll};

use hoa_a2a_types::operations::{self, Capability, ErrorCode, Operation, Reply};
use hoa_a2a_types::stream::{self, StreamCheck};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};

mod envelope;

use envelope::{error_body, error_frame, event_frame, result_body, stream_body};

/// The capabilities the agent's card declares (§3.3.4). Absent means `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// `capabilities.streaming`.
    pub streaming: bool,
    /// `capabilities.pushNotifications`.
    pub push_notifications: bool,
    /// `capabilities.extendedAgentCard`.
    pub extended_agent_card: bool,
}

/// Events a handler hands over as they happen, for a streaming operation.
pub trait EventSource: Send + fmt::Debug {
    /// The next event, `Ready(None)` once the stream is over, or `Pending` (having arranged
    /// for `cx` to be woken) until there is one.
    fn poll_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<A2aObject>>;
}

/// What a handler answers with.
#[derive(Debug)]
pub enum Answer {
    /// One object, for an operation whose reply is a message.
    Object(A2aObject),
    /// Nothing, for an operation whose reply is `google.protobuf.Empty`.
    Empty,
    /// The stream's items in order, for a streaming operation.
    Stream(Vec<A2aObject>),
    /// The stream's items as they happen, for a streaming operation.
    Live(Box<dyn EventSource>),
}

/// The consumer's implementation of the operations. Persistence is the consumer's.
pub trait Handler {
    /// Answers one validated request of `op`.
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send;
}

/// The response to send.
#[derive(Debug)]
pub struct Response {
    /// `application/json`, or `text/event-stream` for a stream.
    pub content_type: &'static str,
    /// The body.
    pub body: Body,
}

/// A response body.
#[derive(Debug)]
pub enum Body {
    /// All of it.
    Whole(Vec<u8>),
    /// Server-sent events, framed as the handler makes them.
    Events(Events),
}

impl Body {
    /// The bytes of a whole body; `None` for a live one.
    #[must_use]
    pub fn whole(&self) -> Option<&[u8]> {
        match self {
            Self::Whole(bytes) => Some(bytes),
            Self::Events(_) => None,
        }
    }
}

/// A live stream's frames: one `data:` event per item, checked as it comes.
#[derive(Debug)]
pub struct Events {
    id: Value,
    message: &'static str,
    source: Box<dyn EventSource>,
    check: StreamCheck,
    done: bool,
}

impl Events {
    /// The next frame, `Ready(None)` after the last, or `Pending` until the handler has one.
    pub fn poll_frame(&mut self, cx: &mut Context<'_>) -> Poll<Option<Vec<u8>>> {
        if self.done {
            return Poll::Ready(None);
        }
        let item = match self.source.poll_event(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Some(item)) => item,
            Poll::Ready(None) => {
                self.done = true;
                return Poll::Ready(match self.check.close() {
                    Ok(_) => None,
                    Err(_) => Some(error_frame(&self.id, ErrorCode::Internal)),
                });
            }
        };
        let kept = item.message() == self.message
            && stream::item_of(item.document()).is_some_and(|i| self.check.push(i).is_ok());
        if kept {
            Poll::Ready(Some(event_frame(&self.id, &item)))
        } else {
            self.done = true;
            Poll::Ready(Some(error_frame(&self.id, ErrorCode::Internal)))
        }
    }
}

const fn gate(op: &Operation, caps: Capabilities) -> Option<ErrorCode> {
    match op.capability {
        Capability::None => None,
        Capability::Streaming if !caps.streaming => Some(ErrorCode::UnsupportedOperation),
        Capability::PushNotifications if !caps.push_notifications => {
            Some(ErrorCode::PushNotificationNotSupported)
        }
        Capability::ExtendedAgentCard if !caps.extended_agent_card => {
            Some(ErrorCode::UnsupportedOperation)
        }
        Capability::Streaming | Capability::PushNotifications | Capability::ExtendedAgentCard => {
            None
        }
    }
}

/// A request that passed every check before the handler.
struct Checked {
    id: Value,
    op: &'static Operation,
    params: A2aObject,
}

/// The JSON-RPC `id` if it is a string, a number or null.
fn request_id(request: &Object) -> Option<Value> {
    match request.get("id") {
        Some(id @ (Value::String(_) | Value::Number(_) | Value::Null)) => Some(id.clone()),
        _ => None,
    }
}

fn check(
    caps: Capabilities,
    version: Option<&str>,
    body: &[u8],
    limits: ResourceLimits,
) -> Result<Checked, (Value, ErrorCode)> {
    let Ok(document) = json::decode(body, limits) else {
        return Err((Value::Null, ErrorCode::JsonParse));
    };
    let Value::Object(request) = document else {
        return Err((Value::Null, ErrorCode::InvalidRequest));
    };
    let Some(id) = request_id(&request) else {
        return Err((Value::Null, ErrorCode::InvalidRequest));
    };
    let jsonrpc = matches!(request.get("jsonrpc"), Some(Value::String(v)) if &**v == "2.0");
    let Some(Value::String(method)) = request.get("method").filter(|_| jsonrpc) else {
        return Err((id, ErrorCode::InvalidRequest));
    };
    if !version.is_some_and(operations::is_version_1_0) {
        return Err((id, ErrorCode::VersionNotSupported));
    }
    let Some(op) = operations::by_jsonrpc(method) else {
        return Err((id, ErrorCode::MethodNotFound));
    };
    if let Some(code) = gate(op, caps) {
        return Err((id, code));
    }
    let params = match request.get("params") {
        None => Value::Object(Object::default()),
        Some(params) => params.clone(),
    };
    match A2aObject::from_value(op.request, params) {
        Ok(params) => Ok(Checked { id, op, params }),
        Err(_) => Err((id, ErrorCode::InvalidParams)),
    }
}

/// The reply, validated against what the operation answers with.
fn reply(op: &Operation, answer: Answer) -> Result<Answer, ErrorCode> {
    let fits = match (&answer, op.reply) {
        (Answer::Object(object), Reply::Message(name)) => object.message() == name,
        (Answer::Empty, Reply::Empty) => true,
        (Answer::Stream(items), Reply::Stream(name)) => {
            !items.is_empty() && items.iter().all(|item| item.message() == name)
        }
        (Answer::Live(_), Reply::Stream(_)) => true,
        _ => false,
    };
    if fits {
        Ok(answer)
    } else {
        Err(ErrorCode::Internal)
    }
}

/// Answers one JSON-RPC request body.
pub async fn dispatch<H: Handler>(
    handler: &H,
    caps: Capabilities,
    version: Option<&str>,
    body: &[u8],
    limits: ResourceLimits,
) -> Response {
    let Checked { id, op, params } = match check(caps, version, body, limits) {
        Ok(checked) => checked,
        Err((id, code)) => return error_body(&id, code),
    };
    let answer = match handler.handle(op, params).await {
        Ok(answer) => reply(op, answer),
        Err(code) => Err(code),
    };
    match answer {
        Ok(Answer::Object(object)) => result_body(&id, &json::encode(object.document())),
        Ok(Answer::Empty) => result_body(&id, b"{}"),
        Ok(Answer::Stream(items)) => stream_body(&id, &items),
        Ok(Answer::Live(source)) => Response {
            content_type: envelope::EVENTS,
            body: Body::Events(Events {
                id,
                message: match op.reply {
                    Reply::Stream(name) => name,
                    Reply::Message(name) => name,
                    Reply::Empty => "",
                },
                source,
                check: StreamCheck::new(),
                done: false,
            }),
        },
        Err(code) => error_body(&id, code),
    }
}
