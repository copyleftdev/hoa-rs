//! The retry classifier (RFC-0013, HOA-036). It never resends an operation whose certainty is
//! `Unknown` unless the operation is idempotent upstream or the consumer opted in by policy.

use hoa_core::ExecutionCertainty;

use crate::error_map::RetryClass;

/// An operation HOA executes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    /// Jev `POST /v1/infer`: billed, and an alias may move between attempts.
    JevInfer,
    /// Jev `GET /v1/models`: no effect.
    JevListModels,
    /// A2A `SendMessage`.
    SendMessage,
    /// A2A `SendStreamingMessage`.
    SendStreamingMessage,
    /// A2A `GetTask`.
    GetTask,
    /// A2A `ListTasks`.
    ListTasks,
    /// A2A `CancelTask`.
    CancelTask,
    /// A2A `SubscribeToTask`.
    SubscribeToTask,
    /// A2A `CreateTaskPushNotificationConfig`.
    CreateTaskPushNotificationConfig,
    /// A2A `GetTaskPushNotificationConfig`.
    GetTaskPushNotificationConfig,
    /// A2A `ListTaskPushNotificationConfigs`.
    ListTaskPushNotificationConfigs,
    /// A2A `DeleteTaskPushNotificationConfig`.
    DeleteTaskPushNotificationConfig,
    /// A2A `GetExtendedAgentCard`.
    GetExtendedAgentCard,
}

impl Operation {
    /// Every operation.
    pub const ALL: [Self; 13] = [
        Self::JevInfer,
        Self::JevListModels,
        Self::SendMessage,
        Self::SendStreamingMessage,
        Self::GetTask,
        Self::ListTasks,
        Self::CancelTask,
        Self::SubscribeToTask,
        Self::CreateTaskPushNotificationConfig,
        Self::GetTaskPushNotificationConfig,
        Self::ListTaskPushNotificationConfigs,
        Self::DeleteTaskPushNotificationConfig,
        Self::GetExtendedAgentCard,
    ];

    /// The name used in `specs/a2a/operations.toml` and the reference (`jev.` for Jev).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::JevInfer => "jev.Infer",
            Self::JevListModels => "jev.ListModels",
            Self::SendMessage => "SendMessage",
            Self::SendStreamingMessage => "SendStreamingMessage",
            Self::GetTask => "GetTask",
            Self::ListTasks => "ListTasks",
            Self::CancelTask => "CancelTask",
            Self::SubscribeToTask => "SubscribeToTask",
            Self::CreateTaskPushNotificationConfig => "CreateTaskPushNotificationConfig",
            Self::GetTaskPushNotificationConfig => "GetTaskPushNotificationConfig",
            Self::ListTaskPushNotificationConfigs => "ListTaskPushNotificationConfigs",
            Self::DeleteTaskPushNotificationConfig => "DeleteTaskPushNotificationConfig",
            Self::GetExtendedAgentCard => "GetExtendedAgentCard",
        }
    }

    /// Whether upstream calls it idempotent (A2A §3.3.1; Jev `ListModels` is a GET).
    #[must_use]
    pub const fn idempotent(self) -> bool {
        matches!(
            self,
            Self::JevListModels
                | Self::GetTask
                | Self::ListTasks
                | Self::CancelTask
                | Self::GetExtendedAgentCard
        )
    }

    const fn bit(self) -> u16 {
        let shift: u16 = match self {
            Self::JevInfer => 0,
            Self::JevListModels => 1,
            Self::SendMessage => 2,
            Self::SendStreamingMessage => 3,
            Self::GetTask => 4,
            Self::ListTasks => 5,
            Self::CancelTask => 6,
            Self::SubscribeToTask => 7,
            Self::CreateTaskPushNotificationConfig => 8,
            Self::GetTaskPushNotificationConfig => 9,
            Self::ListTaskPushNotificationConfigs => 10,
            Self::DeleteTaskPushNotificationConfig => 11,
            Self::GetExtendedAgentCard => 12,
        };
        1 << shift
    }
}

/// The operations the consumer explicitly allows to be resent when their certainty is `Unknown`.
/// Empty by default: HOA never resends a billed inference on its own (F-10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResendPolicy(u16);

impl ResendPolicy {
    /// No opt-in.
    pub const NONE: Self = Self(0);

    /// This policy plus `op`.
    #[must_use]
    pub const fn allow(self, op: Operation) -> Self {
        Self(self.0 | op.bit())
    }

    /// Whether `op` was opted in.
    #[must_use]
    pub const fn allows(self, op: Operation) -> bool {
        self.0 & op.bit() != 0
    }
}

/// Whether the classifier may resend `op` after an attempt ending with `certainty`, where the
/// error (if one was decoded) has `class`.
#[must_use]
pub const fn may_resend(
    op: Operation,
    certainty: ExecutionCertainty,
    class: RetryClass,
    policy: ResendPolicy,
) -> bool {
    match certainty {
        ExecutionCertainty::NotTransmitted => true,
        ExecutionCertainty::RemoteRejected => matches!(class, RetryClass::Eligible),
        ExecutionCertainty::Unknown => op.idempotent() || policy.allows(op),
        ExecutionCertainty::RemoteAccepted | ExecutionCertainty::Completed => false,
    }
}
