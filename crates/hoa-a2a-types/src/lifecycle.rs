//! The A2A v1.0.1 task lifecycle and stream rules (RFC-0008, HOA-021..HOA-023).
//!
//! The pinned specification has no transition table. Every refusal here cites a [`Clause`] from
//! `specs/a2a/lifecycle.toml`; everything the specification does not forbid is permitted
//! (HOA-022). Equals `tools/ref/a2a.py`, held by `tools/a2a_diff.py`.

use core::fmt;

/// `TaskState` from the pinned `a2a.proto`, with its wire names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskState {
    /// `TASK_STATE_UNSPECIFIED`: unknown or indeterminate; never a valid proposed state.
    Unspecified,
    /// `TASK_STATE_SUBMITTED`.
    Submitted,
    /// `TASK_STATE_WORKING`.
    Working,
    /// `TASK_STATE_COMPLETED`: terminal.
    Completed,
    /// `TASK_STATE_FAILED`: terminal.
    Failed,
    /// `TASK_STATE_CANCELED`: terminal.
    Canceled,
    /// `TASK_STATE_INPUT_REQUIRED`: interrupted.
    InputRequired,
    /// `TASK_STATE_REJECTED`: terminal.
    Rejected,
    /// `TASK_STATE_AUTH_REQUIRED`: interrupted.
    AuthRequired,
}

impl TaskState {
    /// Every state, in proto order.
    pub const ALL: [Self; 9] = [
        Self::Unspecified,
        Self::Submitted,
        Self::Working,
        Self::Completed,
        Self::Failed,
        Self::Canceled,
        Self::InputRequired,
        Self::Rejected,
        Self::AuthRequired,
    ];

    /// The proto enum name used on the wire.
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Unspecified => "TASK_STATE_UNSPECIFIED",
            Self::Submitted => "TASK_STATE_SUBMITTED",
            Self::Working => "TASK_STATE_WORKING",
            Self::Completed => "TASK_STATE_COMPLETED",
            Self::Failed => "TASK_STATE_FAILED",
            Self::Canceled => "TASK_STATE_CANCELED",
            Self::InputRequired => "TASK_STATE_INPUT_REQUIRED",
            Self::Rejected => "TASK_STATE_REJECTED",
            Self::AuthRequired => "TASK_STATE_AUTH_REQUIRED",
        }
    }

    /// The state with this wire name, if it is one.
    #[must_use]
    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.wire() == name)
    }

    /// Completed, failed, canceled or rejected: no change leaves it.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Canceled | Self::Rejected
        )
    }

    /// Input-required or auth-required: the task waits on the client.
    #[must_use]
    pub const fn is_interrupted(self) -> bool {
        matches!(self, Self::InputRequired | Self::AuthRequired)
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire())
    }
}

/// A clause of A2A v1.0.1 that a refusal cites (`specs/a2a/lifecycle.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clause {
    /// No state change leaves a terminal state.
    TerminalAbsorbing,
    /// `TASK_STATE_UNSPECIFIED` is never a valid proposed state.
    UnspecifiedInvalid,
    /// A stream begins with a Task or a single Message.
    StreamFirstItem,
    /// A Message stream contains exactly one Message.
    StreamMessageOnly,
    /// After the terminal update, at most one final Task snapshot in the same state may follow.
    StreamFinalSnapshot,
}

impl Clause {
    /// Every clause this crate cites.
    pub const ALL: [Self; 5] = [
        Self::TerminalAbsorbing,
        Self::UnspecifiedInvalid,
        Self::StreamFirstItem,
        Self::StreamMessageOnly,
        Self::StreamFinalSnapshot,
    ];

    /// The clause ID in `specs/a2a/lifecycle.toml`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::TerminalAbsorbing => "terminal-absorbing",
            Self::UnspecifiedInvalid => "unspecified-invalid",
            Self::StreamFirstItem => "stream-first-item",
            Self::StreamMessageOnly => "stream-message-only",
            Self::StreamFinalSnapshot => "stream-final-snapshot",
        }
    }

    /// The diagnostic the clause names.
    #[must_use]
    pub const fn diagnostic(self) -> &'static str {
        match self {
            Self::TerminalAbsorbing => "terminal_reopened",
            Self::UnspecifiedInvalid => "unspecified_state",
            Self::StreamFirstItem => "stream_bad_first_item",
            Self::StreamMessageOnly => "stream_message_not_alone",
            Self::StreamFinalSnapshot => "update_after_terminal",
        }
    }
}

impl fmt::Display for Clause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Whether a task may move from `current` to `proposed` (HOA-021, HOA-022).
///
/// # Errors
/// The clause the change breaks: `UnspecifiedInvalid` for a proposed `TASK_STATE_UNSPECIFIED`,
/// `TerminalAbsorbing` for any change out of a terminal state. Nothing else is refused.
pub const fn validate_transition(current: TaskState, proposed: TaskState) -> Result<(), Clause> {
    if matches!(proposed, TaskState::Unspecified) {
        return Err(Clause::UnspecifiedInvalid);
    }
    if current.is_terminal() && !same(current, proposed) {
        return Err(Clause::TerminalAbsorbing);
    }
    Ok(())
}

const fn same(a: TaskState, b: TaskState) -> bool {
    matches!(
        (a, b),
        (TaskState::Unspecified, TaskState::Unspecified)
            | (TaskState::Submitted, TaskState::Submitted)
            | (TaskState::Working, TaskState::Working)
            | (TaskState::Completed, TaskState::Completed)
            | (TaskState::Failed, TaskState::Failed)
            | (TaskState::Canceled, TaskState::Canceled)
            | (TaskState::InputRequired, TaskState::InputRequired)
            | (TaskState::Rejected, TaskState::Rejected)
            | (TaskState::AuthRequired, TaskState::AuthRequired)
    )
}
