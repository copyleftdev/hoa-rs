//! The shape of a task stream, checked item by item (RFC-0008, HOA-023).
//!
//! `SendStreamingMessage` and `SubscribeToTask` streams start with a Task or a single Message
//! (§3.1.2). A Message stream holds only that Message. After the terminal update, one final Task
//! snapshot in the same state may follow and nothing else (§11.7). A stream that closes before a
//! terminal or interrupted state is reported as interrupted, never complete.

use hoa_core::json::{Object, Value};

use crate::lifecycle::{Clause, TaskState, validate_transition};

/// What one stream item is, as far as the stream rules care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamItem {
    /// A `message`.
    Message,
    /// A `task` snapshot in this state.
    Task(TaskState),
    /// A `statusUpdate` to this state.
    StatusUpdate(TaskState),
    /// An `artifactUpdate`, or any item that carries no state.
    Other,
}

/// How a stream that closed without a violation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamOutcome {
    /// It reached a terminal state.
    Complete,
    /// It closed at input-required or auth-required.
    InterruptedState,
    /// It closed before a terminal or interrupted state.
    Interrupted,
    /// It was a single Message.
    Message,
}

impl StreamOutcome {
    /// The reference's name for the outcome.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::InterruptedState => "interrupted-state",
            Self::Interrupted => "interrupted",
            Self::Message => "message",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Empty,
    Message,
    Task {
        state: TaskState,
        finished_at: Option<usize>,
    },
}

/// Checks a stream as its items arrive. After a refusal every later call returns the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamCheck {
    phase: Phase,
    seen: usize,
    refused: Option<Clause>,
}

impl Default for StreamCheck {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamCheck {
    /// A check for a stream with no items yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            phase: Phase::Empty,
            seen: 0,
            refused: None,
        }
    }

    /// Takes the next item.
    ///
    /// # Errors
    /// The clause the item breaks; the stream is a protocol violation from then on.
    pub fn push(&mut self, item: StreamItem) -> Result<(), Clause> {
        if let Some(clause) = self.refused {
            return Err(clause);
        }
        let index = self.seen;
        self.seen = self.seen.saturating_add(1);
        let next = step(self.phase, index, item);
        match next {
            Ok(phase) => {
                self.phase = phase;
                Ok(())
            }
            Err(clause) => {
                self.refused = Some(clause);
                Err(clause)
            }
        }
    }

    /// The outcome of a stream that closed now.
    ///
    /// # Errors
    /// An earlier refusal, or `StreamFirstItem` for a stream with no items.
    pub const fn close(&self) -> Result<StreamOutcome, Clause> {
        if let Some(clause) = self.refused {
            return Err(clause);
        }
        match self.phase {
            Phase::Empty => Err(Clause::StreamFirstItem),
            Phase::Message => Ok(StreamOutcome::Message),
            Phase::Task { state, .. } => Ok(close_outcome(state)),
        }
    }
}

const fn close_outcome(state: TaskState) -> StreamOutcome {
    if state.is_terminal() {
        StreamOutcome::Complete
    } else if state.is_interrupted() {
        StreamOutcome::InterruptedState
    } else {
        StreamOutcome::Interrupted
    }
}

const fn opening(state: TaskState) -> Option<usize> {
    if state.is_terminal() { Some(0) } else { None }
}

fn step(phase: Phase, index: usize, item: StreamItem) -> Result<Phase, Clause> {
    let (state, finished_at) = match phase {
        Phase::Empty => {
            return match item {
                StreamItem::Message => Ok(Phase::Message),
                StreamItem::Task(state) => Ok(Phase::Task {
                    state,
                    finished_at: opening(state),
                }),
                StreamItem::StatusUpdate(_) | StreamItem::Other => Err(Clause::StreamFirstItem),
            };
        }
        Phase::Message => return Err(Clause::StreamMessageOnly),
        Phase::Task { state, finished_at } => (state, finished_at),
    };
    let task_too_early = matches!(item, StreamItem::Task(_)) && finished_at.is_none();
    if matches!(item, StreamItem::Message) || task_too_early {
        return Err(Clause::StreamFirstItem);
    }
    if let Some(done) = finished_at {
        let snapshot =
            matches!(item, StreamItem::Task(s) if s == state) && Some(index) == done.checked_add(1);
        return if snapshot {
            Ok(phase)
        } else {
            Err(Clause::StreamFinalSnapshot)
        };
    }
    let state = match item {
        StreamItem::Task(new) | StreamItem::StatusUpdate(new) => {
            validate_transition(state, new)?;
            new
        }
        StreamItem::Message | StreamItem::Other => state,
    };
    let finished_at = if state.is_terminal() {
        Some(index)
    } else {
        None
    };
    Ok(Phase::Task { state, finished_at })
}

/// A field's value under its JSON name or its proto name, if present and not null.
fn present<'a>(object: &'a Object, json: &str, proto: &str) -> Option<&'a Value> {
    let get = |key| object.get(key).filter(|v| !matches!(v, Value::Null));
    get(json).or_else(|| get(proto))
}

/// A state by name, or by its proto number (`-0` is 0; adding 0.0 turns -0.0 into 0.0).
fn state(value: Option<&Value>) -> Option<TaskState> {
    match value? {
        Value::String(name) => TaskState::from_wire(name),
        Value::Number(n) => TaskState::ALL
            .into_iter()
            .zip(0_u8..)
            .find(|(_, i)| f64::from(*i).to_bits() == (n.value() + 0.0).to_bits())
            .map(|(s, _)| s),
        _ => None,
    }
}

fn task_state(payload: &Value) -> Option<TaskState> {
    let Value::Object(payload) = payload else {
        return None;
    };
    let Some(Value::Object(status)) = present(payload, "status", "status") else {
        return None;
    };
    state(present(status, "state", "state"))
}

/// The stream-rule view of a valid `StreamResponse` document; `None` for a state the proto
/// does not name. Client and server read items the same way (HOA-023).
#[must_use]
pub fn item_of(response: &Value) -> Option<StreamItem> {
    let Value::Object(response) = response else {
        return Some(StreamItem::Other);
    };
    if let Some(task) = present(response, "task", "task") {
        return task_state(task).map(StreamItem::Task);
    }
    if present(response, "message", "message").is_some() {
        return Some(StreamItem::Message);
    }
    if let Some(update) = present(response, "statusUpdate", "status_update") {
        return task_state(update).map(StreamItem::StatusUpdate);
    }
    Some(StreamItem::Other)
}
