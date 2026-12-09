//! A regional pharmacy as an A2A agent. It keeps its own tasks (hoa-a2a-server keeps none),
//! checks every state change with `validate_transition`, holds orders that need a pharmacist in
//! `INPUT_REQUIRED`, and streams fulfilment as status updates.

use alloc::collections::BTreeMap;
use core::future::Future;
use std::sync::Mutex;

use hoa_a2a_server::{Answer, Handler};
use hoa_a2a_types::lifecycle::{TaskState, validate_transition};
use hoa_a2a_types::operations::{ErrorCode, Operation};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{Object, Value};
use hoa_interop::artifact;

use crate::formulary::{Region, quoted};

extern crate alloc;

#[derive(Debug)]
struct Task {
    state: TaskState,
    order: String,
    handling: String,
    home: String,
}

/// One regional pharmacy.
#[derive(Debug)]
pub(crate) struct Pharmacy {
    pub(crate) region: &'static Region,
    tasks: Mutex<BTreeMap<String, Task>>,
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

/// The request's message, and its first data part.
fn message(params: &A2aObject) -> Option<(&Object, &Object)> {
    let message = object(params.document())?.get("message").and_then(object)?;
    let Some(Value::Array(parts)) = message.get("parts") else {
        return None;
    };
    let data = parts
        .first()
        .and_then(object)?
        .get("data")
        .and_then(object)?;
    Some((message, data))
}

fn status(id: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"state\":\"{}\",\"message\":{{\"messageId\":{},\"role\":\"ROLE_AGENT\",\"taskId\":{},\
         \"contextId\":\"apothecary\",\"parts\":[{{\"text\":{}}}]}}}}",
        state.wire(),
        quoted(&format!("{id}-{}", state.wire().to_lowercase())),
        quoted(id),
        quoted(note)
    )
}

fn task_json(id: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"id\":{},\"contextId\":\"apothecary\",\"status\":{}}}",
        quoted(id),
        status(id, state, note)
    )
}

fn update(id: &str, state: TaskState, note: &str) -> String {
    format!(
        "{{\"statusUpdate\":{{\"taskId\":{},\"contextId\":\"apothecary\",\"status\":{}}}}}",
        quoted(id),
        status(id, state, note)
    )
}

fn reply(message: &str, body: &str) -> Result<A2aObject, ErrorCode> {
    A2aObject::decode(message, body.as_bytes(), artifact::limits()).map_err(|_| ErrorCode::Internal)
}

impl Pharmacy {
    pub(crate) const fn new(region: &'static Region) -> Self {
        Self {
            region,
            tasks: Mutex::new(BTreeMap::new()),
        }
    }

    /// Moves `id` to `next`, refusing a change the lifecycle forbids.
    fn advance(&self, id: &str, next: TaskState) -> Result<(), ErrorCode> {
        let mut tasks = self.tasks.lock().map_err(|_| ErrorCode::Internal)?;
        let task = tasks.get_mut(id).ok_or(ErrorCode::TaskNotFound)?;
        validate_transition(task.state, next).map_err(|_| ErrorCode::UnsupportedOperation)?;
        task.state = next;
        Ok(())
    }

    fn open(&self, data: &Object, state: TaskState) -> Result<String, ErrorCode> {
        let order = text(data, "order").ok_or(ErrorCode::InvalidParams)?;
        let id = format!("{}-{order}", self.region.key);
        let task = Task {
            state,
            order: order.to_owned(),
            handling: text(data, "handling").unwrap_or("standard").to_owned(),
            home: text(data, "home").unwrap_or(self.region.key).to_owned(),
        };
        let mut tasks = self.tasks.lock().map_err(|_| ErrorCode::Internal)?;
        if tasks.contains_key(&id) {
            return Err(ErrorCode::InvalidParams);
        }
        let _replaced = tasks.insert(id.clone(), task);
        Ok(id)
    }

    /// A new order held for a pharmacist, or the pharmacist's answer to one.
    fn send(&self, params: &A2aObject) -> Result<Answer, ErrorCode> {
        let (message, data) = message(params).ok_or(ErrorCode::InvalidParams)?;
        let Some(id) = text(message, "taskId") else {
            let id = self.open(data, TaskState::Submitted)?;
            self.advance(&id, TaskState::InputRequired)?;
            let reason = text(data, "reason").unwrap_or("Held for pharmacist review");
            let body = format!(
                "{{\"task\":{}}}",
                task_json(&id, TaskState::InputRequired, reason)
            );
            return reply("SendMessageResponse", &body).map(Answer::Object);
        };
        let dispense = matches!(data.get("dispense"), Some(Value::Bool(true)));
        let note = text(data, "note").unwrap_or("");
        let next = if dispense {
            TaskState::Working
        } else {
            TaskState::Rejected
        };
        self.advance(id, next)?;
        let body = format!("{{\"task\":{}}}", task_json(id, next, note));
        reply("SendMessageResponse", &body).map(Answer::Object)
    }

    /// The steps this pharmacy reports while it fills `task`.
    fn steps(&self, task: &Task) -> Vec<String> {
        let mut steps = vec![
            format!("Picked at {}", self.region.name),
            "Checked by the pharmacist on duty".to_owned(),
        ];
        if task.handling == "cold_chain" {
            steps.push("Cold-packed for the courier".to_owned());
        }
        if task.home == self.region.key {
            steps.push(format!("Ready for pickup at {}", self.region.name));
        } else {
            let home = crate::formulary::region(&task.home).map_or(task.home.as_str(), |r| r.name);
            steps.push(format!(
                "Dispatched by courier to the patient's home region, {home}"
            ));
        }
        steps
    }

    /// Fills an order, reporting each step: a new order, or one a pharmacist released.
    fn fill(&self, params: &A2aObject) -> Result<Answer, ErrorCode> {
        let (message, data) = message(params).ok_or(ErrorCode::InvalidParams)?;
        let id = match text(message, "taskId") {
            Some(id) => id.to_owned(),
            None => self.open(data, TaskState::Submitted)?,
        };
        let (first, steps, order) = {
            let tasks = self.tasks.lock().map_err(|_| ErrorCode::Internal)?;
            let task = tasks.get(&id).ok_or(ErrorCode::TaskNotFound)?;
            (task.state, self.steps(task), task.order.clone())
        };
        let mut items = vec![format!(
            "{{\"task\":{}}}",
            task_json(
                &id,
                first,
                if first == TaskState::Working {
                    "Released for filling"
                } else {
                    "Order received"
                }
            )
        )];
        if first != TaskState::Working {
            self.advance(&id, TaskState::Working)?;
        }
        for step in &steps {
            items.push(update(&id, TaskState::Working, step));
        }
        items.push(format!(
            "{{\"artifactUpdate\":{{\"taskId\":{},\"contextId\":\"apothecary\",\"artifact\":{{\"artifactId\":{},\
             \"name\":\"dispense-record\",\"parts\":[{{\"data\":{{\"order\":{},\"filled_by\":{}}},\
             \"mediaType\":\"application/json\"}}]}},\"append\":false,\"lastChunk\":true}}}}",
            quoted(&id),
            quoted(&format!("{id}-record")),
            quoted(&order),
            quoted(self.region.key)
        ));
        self.advance(&id, TaskState::Completed)?;
        items.push(update(&id, TaskState::Completed, "Filled"));
        items
            .iter()
            .map(|item| reply("StreamResponse", item))
            .collect::<Result<Vec<_>, _>>()
            .map(Answer::Stream)
    }
}

impl Handler for Pharmacy {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        let answer = match op.rpc {
            "SendMessage" => self.send(&params),
            "SendStreamingMessage" => self.fill(&params),
            _ => Err(ErrorCode::UnsupportedOperation),
        };
        core::future::ready(answer)
    }
}
