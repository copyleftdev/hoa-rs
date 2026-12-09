//! Cancellation outcomes (RFC-0011, HOA-031).
//!
//! Four outcomes stay distinct, and each needs its own proof. Dropping a future, or calling an
//! executor's `cancel`, proves only that the consumer stopped waiting: [`CancelOutcome::LocalCancelled`].
//! Jev has no cancel endpoint, so a Jev call can at most reset its stream.

use core::fmt;

/// What a cancellation proved, recorded as it happened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CancelEvidence {
    /// HOA reset the stream, or closed the connection, with the request in flight.
    pub reset: bool,
    /// An A2A `CancelTask` request was handed to the connection.
    pub cancel_sent: bool,
    /// The server returned the task in `TASK_STATE_CANCELED`.
    pub canceled_task: bool,
}

/// How far a cancellation is proven to have reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CancelOutcome {
    /// The consumer stopped waiting. Nothing is known about the remote.
    LocalCancelled,
    /// HOA reset the stream. The remote may still act on what it received.
    TransportCancelAttempted,
    /// An A2A `CancelTask` request was sent. The remote has not confirmed it.
    CancelRequested,
    /// The remote returned the task in `TASK_STATE_CANCELED`.
    RemoteCancelled,
}

impl CancelOutcome {
    /// Every outcome, in the order of RFC-0011.
    pub const ALL: [Self; 4] = [
        Self::LocalCancelled,
        Self::TransportCancelAttempted,
        Self::CancelRequested,
        Self::RemoteCancelled,
    ];

    /// The strongest outcome the evidence proves. Equals `tools/ref/sim.py` `cancel_outcome`.
    #[must_use]
    pub const fn from_evidence(evidence: CancelEvidence) -> Self {
        if evidence.canceled_task {
            Self::RemoteCancelled
        } else if evidence.cancel_sent {
            Self::CancelRequested
        } else if evidence.reset {
            Self::TransportCancelAttempted
        } else {
            Self::LocalCancelled
        }
    }

    /// The name used in specs and traces.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LocalCancelled => "LocalCancelled",
            Self::TransportCancelAttempted => "TransportCancelAttempted",
            Self::CancelRequested => "CancelRequested",
            Self::RemoteCancelled => "RemoteCancelled",
        }
    }
}

impl fmt::Display for CancelOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::{CancelEvidence, CancelOutcome};

    #[test]
    fn each_outcome_needs_its_own_proof() {
        let mut reached = [false; 4];
        for mask in 0_u8..8 {
            let evidence = CancelEvidence {
                reset: mask & 1 != 0,
                cancel_sent: mask & 2 != 0,
                canceled_task: mask & 4 != 0,
            };
            let got = CancelOutcome::from_evidence(evidence);
            if got == CancelOutcome::RemoteCancelled {
                assert!(evidence.canceled_task, "remote_cancel_unconfirmed");
            }
            if let Some(slot) = CancelOutcome::ALL
                .iter()
                .position(|o| *o == got)
                .and_then(|i| reached.get_mut(i))
            {
                *slot = true;
            }
        }
        assert_eq!(reached, [true; 4], "cancel_outcomes_merged");
        assert_eq!(
            CancelOutcome::ALL.map(CancelOutcome::name),
            [
                "LocalCancelled",
                "TransportCancelAttempted",
                "CancelRequested",
                "RemoteCancelled"
            ]
        );
        let drop = CancelOutcome::from_evidence(CancelEvidence::default());
        assert_eq!(drop, CancelOutcome::LocalCancelled);
    }
}
