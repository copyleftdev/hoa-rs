//! Four A2A agents. Intake hands over the round's applications. The quant prices them and picks
//! the book through agent-calc. The committee holds red-flagged loans in `INPUT_REQUIRED` until a
//! credit officer answers. The scribe streams the minutes back, one section per artifact chunk.

extern crate alloc;

use alloc::collections::BTreeMap;
use core::future::Future;
use std::sync::Mutex;

use hoa_a2a_server::{Answer, Handler};
use hoa_a2a_types::lifecycle::{TaskState, validate_transition};
use hoa_a2a_types::operations::{ErrorCode, Operation};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{Object, Value};
use hoa_interop::artifact;

use crate::book;
use crate::calc::Calls;
use crate::quant;
use crate::wire::{array, object, quoted, text};

const CONTEXT: &str = "strongroom";

fn reply(message: &str, body: &str) -> Result<A2aObject, ErrorCode> {
    A2aObject::decode(message, body.as_bytes(), artifact::limits()).map_err(|_| ErrorCode::Internal)
}

/// The request's message and its first data part.
fn message(params: &A2aObject) -> Option<(&Object, &Object)> {
    let message = object(params.document())?.get("message").and_then(object)?;
    let data = array(message, "parts")
        .first()
        .and_then(object)?
        .get("data")
        .and_then(object)?;
    Some((message, data))
}

fn status(id: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"state\":\"{}\",\"message\":{{\"messageId\":{},\"role\":\"ROLE_AGENT\",\"parts\":[{{\"text\":{}}}]}}}}",
        state.wire(),
        quoted(&format!("{id}-{}", state.wire().to_lowercase())),
        quoted(note)
    )
}

fn task(id: &str, state: TaskState, note: &str, artifact: Option<(&str, &str)>) -> String {
    let artifacts = artifact.map_or(String::new(), |(name, data)| {
        format!(
            ",\"artifacts\":[{{\"artifactId\":{},\"name\":{},\"parts\":[{{\"data\":{data},\
             \"mediaType\":\"application/json\"}}]}}]",
            quoted(&format!("{id}-{name}")),
            quoted(name)
        )
    });
    format!(
        "{{\"task\":{{\"id\":{},\"contextId\":\"{CONTEXT}\",\"status\":{}{artifacts}}}}}",
        quoted(id),
        status(id, state, note)
    )
}

/// A task that ran to completion in one step, carrying one artifact.
fn done(id: &str, note: &str, name: &str, data: &str) -> Result<Answer, ErrorCode> {
    validate_transition(TaskState::Submitted, TaskState::Working)
        .map_err(|_| ErrorCode::Internal)?;
    validate_transition(TaskState::Working, TaskState::Completed)
        .map_err(|_| ErrorCode::Internal)?;
    let body = task(id, TaskState::Completed, note, Some((name, data)));
    reply("SendMessageResponse", &body).map(Answer::Object)
}

fn only_send(
    op: &'static Operation,
    answer: impl FnOnce() -> Result<Answer, ErrorCode>,
) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
    core::future::ready(match op.rpc {
        "SendMessage" => answer(),
        _ => Err(ErrorCode::UnsupportedOperation),
    })
}

/// Intake: the round's applications, as they came from the relationship managers.
#[derive(Debug)]
pub(crate) struct Intake;

impl Handler for Intake {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        only_send(op, move || {
            let (_, data) = message(&params).ok_or(ErrorCode::InvalidParams)?;
            let round = text(data, "round").ok_or(ErrorCode::InvalidParams)?;
            let note = "Applications collected from the relationship managers";
            done(
                &format!("intake-{round}"),
                note,
                "applications",
                &book::artifact_data(),
            )
        })
    }
}

/// The quant: agent-calc behind A2A. `price` values each loan; `offer` prices counter-offers;
/// `allocate` picks the book.
#[derive(Debug)]
pub(crate) struct Quant {
    pub(crate) calls: Calls,
    /// Why the last calculation failed, for the desk to report.
    pub(crate) failure: Mutex<Option<String>>,
}

impl Quant {
    fn answer(&self, params: &A2aObject) -> Result<Answer, ErrorCode> {
        let (_, data) = message(params).ok_or(ErrorCode::InvalidParams)?;
        let loans = book::from_artifact(data).map_err(|_| ErrorCode::InvalidParams)?;
        let outcome = match text(data, "phase") {
            Some("price") => quant::price(&self.calls, &loans).map(|p| ("pricing", "priced", p)),
            Some("offer") => quant::asks(data, &loans)
                .and_then(|asks| quant::offer(&self.calls, &loans, &asks))
                .map(|o| ("offers", "priced offers for", o)),
            Some("allocate") => {
                quant::allocate(&self.calls, &loans, data).map(|a| ("allocation", "allocated", a))
            }
            _ => return Err(ErrorCode::InvalidParams),
        };
        // A failed calculation fails the task; the desk reports the reason kept here.
        let (name, verb, result) = outcome.map_err(|reason| {
            if let Ok(mut failure) = self.failure.lock() {
                *failure = Some(reason);
            }
            ErrorCode::Internal
        })?;
        let note = format!("agent-calc {verb} {} applications", loans.len());
        done(&format!("quant-{name}"), &note, name, &result)
    }
}

impl Handler for Quant {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        only_send(op, move || self.answer(&params))
    }
}

/// The credit committee: holds a red-flagged loan until a credit officer answers on its task.
#[derive(Debug, Default)]
pub(crate) struct Committee {
    tasks: Mutex<BTreeMap<String, TaskState>>,
}

impl Committee {
    fn advance(&self, id: &str, next: TaskState) -> Result<(), ErrorCode> {
        let mut tasks = self.tasks.lock().map_err(|_| ErrorCode::Internal)?;
        if !tasks.contains_key(id) && tasks.len() >= 16 {
            return Err(ErrorCode::Internal);
        }
        let state = tasks.entry(id.to_owned()).or_insert(TaskState::Submitted);
        validate_transition(*state, next).map_err(|_| ErrorCode::UnsupportedOperation)?;
        *state = next;
        Ok(())
    }

    fn answer(&self, params: &A2aObject) -> Result<Answer, ErrorCode> {
        let (message, data) = message(params).ok_or(ErrorCode::InvalidParams)?;
        let note = text(data, "note").ok_or(ErrorCode::InvalidParams)?;
        let (id, next) = match text(message, "taskId") {
            None => {
                let loan = text(data, "loan").ok_or(ErrorCode::InvalidParams)?;
                (format!("hold-{loan}"), TaskState::InputRequired)
            }
            Some(id) => {
                let fund = matches!(data.get("fund"), Some(Value::Bool(true)));
                if fund {
                    self.advance(id, TaskState::Working)?;
                }
                let next = if fund {
                    TaskState::Completed
                } else {
                    TaskState::Rejected
                };
                (id.to_owned(), next)
            }
        };
        self.advance(&id, next)?;
        reply("SendMessageResponse", &task(&id, next, note, None)).map(Answer::Object)
    }
}

impl Handler for Committee {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        only_send(op, move || self.answer(&params))
    }
}

/// The scribe: writes the minutes back as a streamed document.
#[derive(Debug)]
pub(crate) struct Scribe;

fn chunk(id: &str, n: usize, last: bool, section: &Object) -> Result<String, ErrorCode> {
    let heading = text(section, "heading").ok_or(ErrorCode::InvalidParams)?;
    let body = text(section, "body").ok_or(ErrorCode::InvalidParams)?;
    Ok(format!(
        "{{\"artifactUpdate\":{{\"taskId\":{},\"contextId\":\"{CONTEXT}\",\"artifact\":{{\"artifactId\":{},\
         \"name\":\"committee-minutes\",\"parts\":[{{\"text\":{}}}]}},\"append\":{},\"lastChunk\":{last}}}}}",
        quoted(id),
        quoted(&format!("{id}-minutes")),
        quoted(&format!("## {heading}\n\n{body}\n\n")),
        n > 0
    ))
}

fn update(id: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"statusUpdate\":{{\"taskId\":{},\"contextId\":\"{CONTEXT}\",\"status\":{}}}}}",
        quoted(id),
        status(id, state, note)
    )
}

impl Scribe {
    fn write(params: &A2aObject) -> Result<Answer, ErrorCode> {
        let (_, data) = message(params).ok_or(ErrorCode::InvalidParams)?;
        let id = format!(
            "minutes-{}",
            text(data, "round").ok_or(ErrorCode::InvalidParams)?
        );
        let sections = array(data, "sections");
        if sections.is_empty() || sections.len() > 16 {
            return Err(ErrorCode::InvalidParams);
        }
        let mut items = vec![format!(
            "{{\"task\":{{\"id\":{},\"contextId\":\"{CONTEXT}\",\"status\":{}}}}}",
            quoted(&id),
            status(&id, TaskState::Submitted, "Minutes received")
        )];
        validate_transition(TaskState::Submitted, TaskState::Working)
            .map_err(|_| ErrorCode::Internal)?;
        items.push(update(&id, TaskState::Working, "Writing the minutes"));
        for (n, section) in sections.iter().enumerate() {
            let section = object(section).ok_or(ErrorCode::InvalidParams)?;
            items.push(chunk(&id, n, n + 1 == sections.len(), section)?);
        }
        validate_transition(TaskState::Working, TaskState::Completed)
            .map_err(|_| ErrorCode::Internal)?;
        items.push(update(&id, TaskState::Completed, "Minutes written"));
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
        core::future::ready(match op.rpc {
            "SendStreamingMessage" => Self::write(&params),
            _ => Err(ErrorCode::UnsupportedOperation),
        })
    }
}
