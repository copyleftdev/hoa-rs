//! Execution certainty (RFC-0011, HOA-030..HOA-032).
//!
//! Certainty is derived only from evidence an attempt actually produced. It is never set by a
//! caller, and an `Unknown` outcome is never resent without an explicit consumer policy.

use core::fmt;

/// What the transport observed about the response of one attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseEvidence {
    /// No response was decoded.
    None,
    /// A complete response was decoded and it was an error from the remote.
    DecodedError,
    /// A complete, valid response was decoded.
    DecodedOk,
    /// A complete A2A Task was decoded and it is not terminal: the remote accepted the work
    /// (RFC-0011 table). The Jev reference never produces this.
    DecodedAccepted,
}

/// Everything one attempt proved. Built by the transport as events happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// At least one request byte was handed to the connection.
    pub wrote: bool,
    /// What was decoded back.
    pub response: ResponseEvidence,
}

/// What HOA can prove about whether the remote acted on a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExecutionCertainty {
    /// No byte left the process; the remote cannot have acted.
    NotTransmitted,
    /// Bytes left but no complete response came back; the remote may have acted.
    Unknown,
    /// The remote answered with an error that proves it did not act.
    RemoteRejected,
    /// The remote accepted the request; its result is not yet known.
    RemoteAccepted,
    /// The remote answered with a complete result.
    Completed,
}

impl ExecutionCertainty {
    /// Every certainty, in the order of RFC-0011.
    pub const ALL: [Self; 5] = [
        Self::NotTransmitted,
        Self::Unknown,
        Self::RemoteRejected,
        Self::RemoteAccepted,
        Self::Completed,
    ];

    /// Derive certainty from evidence. On the evidence the Jev reference models, this equals
    /// `tools/ref/sim.py` `certainty_from`.
    #[must_use]
    pub const fn from_evidence(evidence: Evidence) -> Self {
        if !evidence.wrote {
            return Self::NotTransmitted;
        }
        match evidence.response {
            ResponseEvidence::DecodedError => Self::RemoteRejected,
            ResponseEvidence::DecodedOk => Self::Completed,
            ResponseEvidence::DecodedAccepted => Self::RemoteAccepted,
            ResponseEvidence::None => Self::Unknown,
        }
    }

    /// The name used in specs and fixtures.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NotTransmitted => "NotTransmitted",
            Self::Unknown => "Unknown",
            Self::RemoteRejected => "RemoteRejected",
            Self::RemoteAccepted => "RemoteAccepted",
            Self::Completed => "Completed",
        }
    }

    /// Whether an automatic resend may be considered at all. `Unknown` needs a consumer policy;
    /// `Completed` and `RemoteAccepted` are never resent.
    #[must_use]
    pub const fn resend_without_policy(self) -> bool {
        matches!(self, Self::NotTransmitted | Self::RemoteRejected)
    }
}

impl fmt::Display for ExecutionCertainty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(wrote: bool, response: ResponseEvidence) -> Evidence {
        Evidence { wrote, response }
    }

    #[test]
    fn matches_reference_certainty_from() {
        use ResponseEvidence::{DecodedAccepted, DecodedError, DecodedOk, None};
        // A response without a write is impossible in practice; the reference still says
        // NotTransmitted, because "write" is checked first.
        for r in [None, DecodedError, DecodedOk, DecodedAccepted] {
            assert_eq!(
                ExecutionCertainty::from_evidence(ev(false, r)).name(),
                "NotTransmitted"
            );
        }
        assert_eq!(
            ExecutionCertainty::from_evidence(ev(true, None)).name(),
            "Unknown"
        );
        assert_eq!(
            ExecutionCertainty::from_evidence(ev(true, DecodedError)).name(),
            "RemoteRejected"
        );
        assert_eq!(
            ExecutionCertainty::from_evidence(ev(true, DecodedOk)).name(),
            "Completed"
        );
    }

    #[test]
    fn unknown_is_never_resent_without_policy() {
        assert!(!ExecutionCertainty::Unknown.resend_without_policy());
        assert!(!ExecutionCertainty::Completed.resend_without_policy());
        assert!(!ExecutionCertainty::RemoteAccepted.resend_without_policy());
    }

    #[test]
    fn remote_accepted_only_from_a_decoded_task() {
        let e = ev(true, ResponseEvidence::DecodedAccepted);
        assert_eq!(
            ExecutionCertainty::from_evidence(e),
            ExecutionCertainty::RemoteAccepted
        );
    }
}
