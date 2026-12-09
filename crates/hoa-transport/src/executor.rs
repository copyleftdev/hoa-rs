//! The executor core (RFC-0011, RFC-0012, RFC-0013): permits, the bounded queue, attempts,
//! certainty from evidence, deadlines, cancellation and the retry classifier.
//!
//! It is a deterministic state machine. Time is a tick the caller passes in, and the network is a
//! [`Peer`] the caller supplies, so the same code runs under the seeded simulator and, from the
//! transport slice on, over a real connection. Every observable step is written to a [`Sink`].
//!
//! Order per request (RFC-0012): acquire a permit, then allocate, then transmit.

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::num::{NonZeroU32, NonZeroUsize};

use hoa_core::{CancelOutcome, Evidence, ExecutionCertainty, ResponseEvidence};

use crate::retry::{Operation, ResendPolicy};

/// A simulated or real instant, in ticks of the caller's clock.
pub type Tick = u64;

/// A request the executor knows, by its position in registration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(usize);

impl RequestId {
    /// The request's position in registration order.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Executor bounds. No bound has an invented default: the consumer sets each (RFC-0012, OQ-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Requests holding a permit at once.
    pub max_inflight: NonZeroUsize,
    /// Requests waiting for a permit at once; more are refused with `ResourceExhausted`.
    pub max_queued: usize,
    /// Attempts per request, the first included.
    pub max_attempts: NonZeroU32,
    /// Operations the consumer allows to be resent when their certainty is `Unknown`.
    pub policy: ResendPolicy,
}

/// One unit of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    /// What it does upstream.
    pub op: Operation,
    /// The tick by which it must have finished.
    pub deadline: Tick,
}

/// How a request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A decoded success.
    Ok,
    /// An error that was not, or could no longer be, resent.
    Error,
    /// The consumer stopped waiting. This is local cancellation only (RFC-0011).
    Cancelled,
    /// The deadline passed.
    DeadlineExceeded,
    /// No permit and no queue space.
    ResourceExhausted,
}

impl Outcome {
    /// The name used in the reference trace.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ok => "Ok",
            Self::Error => "Error",
            Self::Cancelled => "Cancelled",
            Self::DeadlineExceeded => "DeadlineExceeded",
            Self::ResourceExhausted => "ResourceExhausted",
        }
    }
}

/// An observable step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A permit was acquired.
    Permit,
    /// The request buffer was allocated.
    Alloc,
    /// The request is waiting for a permit.
    Queued,
    /// An attempt started; `label` is what the peer called it.
    Attempt {
        /// 1 for the first attempt.
        attempt: u32,
        /// The peer's name for the attempt.
        label: &'static str,
    },
    /// Request bytes reached the transport.
    Write {
        /// The attempt.
        attempt: u32,
    },
    /// A response arrived.
    Response {
        /// Its HTTP status.
        status: u16,
        /// Whether its body decoded.
        decoded: bool,
    },
    /// The classifier resent the request.
    Retry {
        /// The attempt that ended.
        attempt: u32,
        /// What that attempt proved.
        certainty: ExecutionCertainty,
    },
    /// The request ended.
    Finish {
        /// How.
        outcome: Outcome,
        /// What the last attempt proved.
        certainty: ExecutionCertainty,
        /// For `Cancelled` only: how far the cancellation is proven to reach (HOA-031).
        cancel: Option<CancelOutcome>,
    },
    /// The permit was returned.
    Release,
}

/// A step, when it happened and to which request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    /// When.
    pub at: Tick,
    /// Which request.
    pub request: RequestId,
    /// What.
    pub event: Event,
}

/// Where steps go.
pub trait Sink {
    /// Takes one step.
    fn record(&mut self, record: Record);
}

impl Sink for Vec<Record> {
    fn record(&mut self, record: Record) {
        self.push(record);
    }
}

/// What starting an attempt did on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Begin {
    /// The peer's name for the attempt.
    pub label: &'static str,
    /// Whether any request byte reached the transport.
    pub wrote: bool,
}

/// How an attempt's exchange ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// A response whose body decoded.
    Decoded(u16),
    /// A response whose body did not decode.
    Undecodable(u16),
    /// The connection closed with no response.
    Closed,
}

/// The network as the executor sees it.
pub trait Peer {
    /// Starts attempt `attempt` of `request`.
    fn begin(&mut self, request: RequestId, attempt: u32, now: Tick) -> Begin;
    /// The attempt's reply, once there is one.
    fn reply(&mut self, request: RequestId, now: Tick) -> Option<Reply>;
}

/// A call the executor refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutorError {
    /// The request table is at its capacity.
    TableFull,
    /// No request has this id.
    UnknownRequest,
    /// The request has already arrived.
    AlreadyArrived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    New,
    Queued,
    Active,
    Done,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    job: Job,
    phase: Phase,
    attempt: u32,
    wrote: bool,
    response: ResponseEvidence,
    cancel: bool,
}

impl Slot {
    const fn certainty(&self) -> ExecutionCertainty {
        ExecutionCertainty::from_evidence(Evidence {
            wrote: self.wrote,
            response: self.response,
        })
    }
}

/// The executor core.
#[derive(Debug)]
pub struct Executor {
    config: Config,
    free: usize,
    queue: VecDeque<RequestId>,
    slots: Vec<Slot>,
    capacity: usize,
}

mod step;
