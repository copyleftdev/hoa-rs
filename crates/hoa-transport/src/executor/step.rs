//! The executor's transitions, one function per step of the reference model.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use hoa_core::{CancelEvidence, CancelOutcome, ExecutionCertainty, ResponseEvidence};

use super::{
    Config, Event, Executor, ExecutorError, Job, Outcome, Peer, Phase, Record, Reply, RequestId,
    Sink, Slot, Tick,
};
use crate::error_map::{self, RawCode, RetryClass, Source};
use crate::retry;

type Step = Result<(), ExecutorError>;

impl Executor {
    /// An executor for at most `capacity` requests. Allocates its tables once, here.
    #[must_use]
    pub fn new(config: Config, capacity: usize) -> Self {
        Self {
            config,
            free: config.max_inflight.get(),
            queue: VecDeque::with_capacity(config.max_queued),
            slots: Vec::with_capacity(capacity),
            capacity,
        }
    }

    /// Registers a job; it does nothing until it [arrives](Self::arrive).
    ///
    /// # Errors
    /// `TableFull` at capacity.
    pub fn register(&mut self, job: Job) -> Result<RequestId, ExecutorError> {
        if self.slots.len() >= self.capacity {
            return Err(ExecutorError::TableFull);
        }
        let id = RequestId(self.slots.len());
        let slot = Slot {
            job,
            phase: Phase::New,
            attempt: 0,
            wrote: false,
            response: ResponseEvidence::None,
            cancel: false,
        };
        self.slots.push(slot);
        Ok(id)
    }

    /// Free permits now.
    #[must_use]
    pub const fn free_permits(&self) -> usize {
        self.free
    }

    /// Whether the request holds a permit or waits for one.
    #[must_use]
    pub fn is_pending(&self, id: RequestId) -> bool {
        self.slots
            .get(id.0)
            .is_some_and(|s| matches!(s.phase, Phase::Queued | Phase::Active))
    }

    /// Records that the consumer stopped waiting. Takes effect at the next poll while active.
    ///
    /// # Errors
    /// `UnknownRequest`.
    pub fn cancel(&mut self, id: RequestId) -> Step {
        self.slot(id)?.cancel = true;
        Ok(())
    }

    /// The request asks for a permit: it starts, waits, or is refused with `ResourceExhausted`.
    ///
    /// # Errors
    /// `UnknownRequest`, or `AlreadyArrived`.
    pub fn arrive(
        &mut self,
        id: RequestId,
        now: Tick,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        if self.slot(id)?.phase != Phase::New {
            return Err(ExecutorError::AlreadyArrived);
        }
        if self.free > 0 {
            return self.start(id, now, peer, sink);
        }
        if self.queue.len() < self.config.max_queued {
            self.queue.push_back(id);
            self.slot(id)?.phase = Phase::Queued;
            sink.record(Record {
                at: now,
                request: id,
                event: Event::Queued,
            });
            return Ok(());
        }
        let refused = ExecutionCertainty::NotTransmitted;
        self.finish(
            id,
            now,
            Outcome::ResourceExhausted,
            refused,
            false,
            peer,
            sink,
        )
    }

    /// Advances one request to `now`: queue deadline, then cancellation, deadline and reply.
    ///
    /// # Errors
    /// `UnknownRequest`.
    pub fn poll(
        &mut self,
        id: RequestId,
        now: Tick,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        let slot = *self.slot(id)?;
        if slot.phase == Phase::Queued && now >= slot.job.deadline {
            self.queue.retain(|q| *q != id);
            let never = ExecutionCertainty::NotTransmitted;
            return self.finish(id, now, Outcome::DeadlineExceeded, never, false, peer, sink);
        }
        if slot.phase != Phase::Active {
            return Ok(());
        }
        if slot.cancel {
            return self.finish(
                id,
                now,
                Outcome::Cancelled,
                slot.certainty(),
                true,
                peer,
                sink,
            );
        }
        if now >= slot.job.deadline {
            let outcome = Outcome::DeadlineExceeded;
            return self.finish(id, now, outcome, slot.certainty(), true, peer, sink);
        }
        match peer.reply(id, now) {
            Some(reply) => self.resolve(id, now, reply, peer, sink),
            None => Ok(()),
        }
    }

    fn slot(&mut self, id: RequestId) -> Result<&mut Slot, ExecutorError> {
        self.slots
            .get_mut(id.0)
            .ok_or(ExecutorError::UnknownRequest)
    }

    fn start(
        &mut self,
        id: RequestId,
        now: Tick,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        debug_assert!(self.free > 0, "a request starts only with a free permit");
        self.free -= 1;
        sink.record(Record {
            at: now,
            request: id,
            event: Event::Permit,
        });
        sink.record(Record {
            at: now,
            request: id,
            event: Event::Alloc,
        });
        self.attempt(id, now, peer, sink)
    }

    fn attempt(
        &mut self,
        id: RequestId,
        now: Tick,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        let slot = self.slot(id)?;
        slot.attempt = slot.attempt.saturating_add(1);
        slot.phase = Phase::Active;
        slot.wrote = false;
        slot.response = ResponseEvidence::None;
        let attempt = slot.attempt;
        let begin = peer.begin(id, attempt, now);
        sink.record(Record {
            at: now,
            request: id,
            event: Event::Attempt {
                attempt,
                label: begin.label,
            },
        });
        if begin.wrote {
            self.slot(id)?.wrote = true;
            sink.record(Record {
                at: now,
                request: id,
                event: Event::Write { attempt },
            });
        }
        Ok(())
    }

    fn resolve(
        &mut self,
        id: RequestId,
        now: Tick,
        reply: Reply,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        let status = match reply {
            Reply::Undecodable(status) => {
                sink.record(Record {
                    at: now,
                    request: id,
                    event: Event::Response {
                        status,
                        decoded: false,
                    },
                });
                Some(status)
            }
            Reply::Decoded(status) => {
                self.slot(id)?.response = error_map::jev_evidence(status);
                sink.record(Record {
                    at: now,
                    request: id,
                    event: Event::Response {
                        status,
                        decoded: true,
                    },
                });
                Some(status)
            }
            Reply::Closed => None,
        };
        let slot = *self.slot(id)?;
        let certainty = slot.certainty();
        if certainty == ExecutionCertainty::Completed {
            return self.finish(id, now, Outcome::Ok, certainty, true, peer, sink);
        }
        let class = status
            .and_then(|s| error_map::lookup(Source::Jev, RawCode::Http(s)))
            .map_or(RetryClass::Never, |row| row.retry);
        let resend = retry::may_resend(slot.job.op, certainty, class, self.config.policy);
        if resend && slot.attempt < self.config.max_attempts.get() {
            let event = Event::Retry {
                attempt: slot.attempt,
                certainty,
            };
            sink.record(Record {
                at: now,
                request: id,
                event,
            });
            return self.attempt(id, now, peer, sink);
        }
        self.finish(id, now, Outcome::Error, certainty, true, peer, sink)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        id: RequestId,
        now: Tick,
        outcome: Outcome,
        certainty: ExecutionCertainty,
        holds: bool,
        peer: &mut dyn Peer,
        sink: &mut dyn Sink,
    ) -> Step {
        self.slot(id)?.phase = Phase::Done;
        let cancel = cancel_proof(outcome);
        sink.record(Record {
            at: now,
            request: id,
            event: Event::Finish {
                outcome,
                certainty,
                cancel,
            },
        });
        if !holds {
            return Ok(());
        }
        self.free += 1;
        debug_assert!(
            self.free <= self.config.max_inflight.get(),
            "a permit returned twice"
        );
        sink.record(Record {
            at: now,
            request: id,
            event: Event::Release,
        });
        match self.queue.pop_front() {
            Some(next) => self.start(next, now, peer, sink),
            None => Ok(()),
        }
    }
}

/// What a cancellation proves here (HOA-031). The executor never resets a stream or sends an
/// A2A `CancelTask`, so a cancel, like a dropped future, proves only local cancellation.
fn cancel_proof(outcome: Outcome) -> Option<CancelOutcome> {
    (outcome == Outcome::Cancelled).then(|| CancelOutcome::from_evidence(CancelEvidence::default()))
}
