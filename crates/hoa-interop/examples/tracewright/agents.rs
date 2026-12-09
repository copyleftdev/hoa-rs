//! Two A2A agents. The tracer runs vajra's tools on the log corpus and answers with its
//! findings as an artifact. The scribe takes the finished review and streams it back as a
//! document, one section per artifact chunk.

use core::future::Future;
use std::sync::Mutex;

use hoa_a2a_server::{Answer, Handler};
use hoa_a2a_types::lifecycle::{TaskState, validate_transition};
use hoa_a2a_types::operations::{ErrorCode, Operation};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::Object;
use hoa_interop::artifact;

use crate::evidence::artifact_data;
use crate::tools::Toolbox;
use crate::wire::{array, object, quoted, text};

fn reply(message: &str, body: &str) -> Result<A2aObject, ErrorCode> {
    A2aObject::decode(message, body.as_bytes(), artifact::limits()).map_err(|_| ErrorCode::Internal)
}

/// The request's first data part.
fn data(params: &A2aObject) -> Option<&Object> {
    let message = object(params.document())?.get("message").and_then(object)?;
    array(message, "parts")
        .first()
        .and_then(object)?
        .get("data")
        .and_then(object)
}

fn status(state: TaskState, note: &str) -> String {
    format!(
        "{{\"state\":\"{}\",\"message\":{{\"messageId\":{},\"role\":\"ROLE_AGENT\",\"parts\":[{{\"text\":{}}}]}}}}",
        state.wire(),
        quoted(&format!("status-{}", state.wire().to_lowercase())),
        quoted(note)
    )
}

/// The tracer: vajra's tool calls, behind A2A.
#[derive(Debug)]
pub(crate) struct Tracer {
    pub(crate) tools: Toolbox,
    /// vajra's replies from the last trace, as received, for `--save-tools`.
    pub(crate) replies: Mutex<Vec<u8>>,
}

impl Tracer {
    fn trace(&self, params: &A2aObject) -> Result<Answer, ErrorCode> {
        let incident = data(params)
            .and_then(|d| text(d, "incident"))
            .ok_or(ErrorCode::InvalidParams)?;
        let results = self.tools.run().map_err(|_| ErrorCode::Internal)?;
        let mut replies = self.replies.lock().map_err(|_| ErrorCode::Internal)?;
        replies.clone_from(&results.raw);
        drop(replies);
        let id = format!("trace-{incident}");
        validate_transition(TaskState::Submitted, TaskState::Completed)
            .map_err(|_| ErrorCode::Internal)?;
        let body = format!(
            "{{\"task\":{{\"id\":{},\"contextId\":{},\"status\":{},\"artifacts\":[{{\"artifactId\":{},\
             \"name\":\"vajra-findings\",\"parts\":[{{\"data\":{},\"mediaType\":\"application/json\"}}]}}]}}}}",
            quoted(&id),
            quoted(incident),
            status(
                TaskState::Completed,
                "vajra_cascade and vajra_drift ran on the corpus"
            ),
            quoted(&format!("{id}-findings")),
            artifact_data(&results.server, &results.cascade, &results.drift),
        );
        reply("SendMessageResponse", &body).map(Answer::Object)
    }
}

impl Handler for Tracer {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        let answer = match op.rpc {
            "SendMessage" => self.trace(&params),
            _ => Err(ErrorCode::UnsupportedOperation),
        };
        core::future::ready(answer)
    }
}

/// The scribe: writes the review back as a streamed document.
#[derive(Debug)]
pub(crate) struct Scribe;

fn chunk(task: &str, n: usize, last: bool, section: &Object) -> Result<String, ErrorCode> {
    let heading = text(section, "heading").ok_or(ErrorCode::InvalidParams)?;
    let body = text(section, "body").ok_or(ErrorCode::InvalidParams)?;
    Ok(format!(
        "{{\"artifactUpdate\":{{\"taskId\":{},\"contextId\":\"tracewright\",\"artifact\":{{\"artifactId\":{},\
         \"name\":\"incident-review\",\"parts\":[{{\"text\":{}}}]}},\"append\":{},\"lastChunk\":{last}}}}}",
        quoted(task),
        quoted(&format!("{task}-review")),
        quoted(&format!("## {heading}\n\n{body}\n\n")),
        n > 0
    ))
}

fn update(task: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"statusUpdate\":{{\"taskId\":{},\"contextId\":\"tracewright\",\"status\":{}}}}}",
        quoted(task),
        status(state, note)
    )
}

impl Scribe {
    fn write(params: &A2aObject) -> Result<Answer, ErrorCode> {
        let data = data(params).ok_or(ErrorCode::InvalidParams)?;
        let task = text(data, "incident").ok_or(ErrorCode::InvalidParams)?;
        let sections = array(data, "sections");
        if sections.is_empty() || sections.len() > 16 {
            return Err(ErrorCode::InvalidParams);
        }
        let mut state = TaskState::Submitted;
        let mut items = vec![format!(
            "{{\"task\":{{\"id\":{},\"contextId\":\"tracewright\",\"status\":{}}}}}",
            quoted(task),
            status(state, "Review received")
        )];
        validate_transition(state, TaskState::Working).map_err(|_| ErrorCode::Internal)?;
        state = TaskState::Working;
        items.push(update(task, state, "Writing the review"));
        for (n, section) in sections.iter().enumerate() {
            let section = object(section).ok_or(ErrorCode::InvalidParams)?;
            items.push(chunk(task, n, n + 1 == sections.len(), section)?);
        }
        validate_transition(state, TaskState::Completed).map_err(|_| ErrorCode::Internal)?;
        items.push(update(task, TaskState::Completed, "Review written"));
        items
            .iter()
            .map(|item| reply("StreamResponse", item))
            .collect::<Result<Vec<_>, _>>()
            .map(Answer::Stream)
    }
}

impl Handler for Scribe {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        let answer = match op.rpc {
            "SendStreamingMessage" => Self::write(&params),
            _ => Err(ErrorCode::UnsupportedOperation),
        };
        core::future::ready(answer)
    }
}
