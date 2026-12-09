use core::num::{NonZeroU32, NonZeroUsize};

use hoa_core::{ErrorKind, ExecutionCertainty, ResponseEvidence};

use crate::error_map::{self, ROWS, RawCode, RetryClass, Source};
use crate::executor::{
    Begin, Config, Event, Executor, Job, Outcome, Peer, Record, Reply, RequestId, Tick,
};
use crate::retry::{self, Operation, ResendPolicy};

/// A peer whose every attempt writes and then never answers.
struct Silent;

impl Peer for Silent {
    fn begin(&mut self, _: RequestId, _: u32, _: Tick) -> Begin {
        Begin {
            label: "stall",
            wrote: true,
        }
    }
    fn reply(&mut self, _: RequestId, _: Tick) -> Option<Reply> {
        None
    }
}

/// A peer that answers every attempt at once with the same reply.
struct Answers(Reply);

impl Peer for Answers {
    fn begin(&mut self, _: RequestId, _: u32, _: Tick) -> Begin {
        Begin {
            label: "answer",
            wrote: true,
        }
    }
    fn reply(&mut self, _: RequestId, _: Tick) -> Option<Reply> {
        Some(self.0)
    }
}

fn config(inflight: usize, queued: usize) -> Config {
    Config {
        max_inflight: NonZeroUsize::new(inflight).unwrap(),
        max_queued: queued,
        max_attempts: NonZeroU32::new(3).unwrap(),
        policy: ResendPolicy::NONE,
    }
}

fn finishes(trace: &[Record]) -> Vec<(usize, Outcome, ExecutionCertainty)> {
    trace
        .iter()
        .filter_map(|r| match r.event {
            Event::Finish {
                outcome, certainty, ..
            } => Some((r.request.get(), outcome, certainty)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_row_maps_to_its_kind_and_keeps_the_raw_code() {
    for row in &ROWS {
        let code = match row.matches {
            error_map::Match::JsonRpc(c) | error_map::Match::JsonRpcOrHttp(c, _) => {
                RawCode::JsonRpc(c)
            }
            error_map::Match::Http(h) => RawCode::Http(h),
            error_map::Match::Http5xx => RawCode::Http(503),
        };
        let mapped = error_map::to_error(row.source, code);
        assert_eq!((mapped.kind, mapped.raw), (row.kind, code), "{}", row.name);
    }
    let unknown = error_map::to_error(Source::Jev, RawCode::Http(418));
    assert_eq!(
        (unknown.kind, unknown.raw),
        (ErrorKind::Remote, RawCode::Http(418))
    );
    assert_eq!(Source::A2aHttp.name(), "a2a-http");
    assert_eq!(RetryClass::Policy.name(), "policy");
}

#[test]
fn a_decoded_jev_error_proves_rejection_only_where_its_row_says_so() {
    assert_eq!(error_map::jev_evidence(200), ResponseEvidence::DecodedOk);
    assert_eq!(error_map::jev_evidence(429), ResponseEvidence::DecodedError);
    assert_eq!(error_map::jev_evidence(529), ResponseEvidence::DecodedError);
    assert_eq!(error_map::jev_evidence(500), ResponseEvidence::None);
    assert_eq!(error_map::jev_evidence(418), ResponseEvidence::None);
    let row = error_map::lookup(Source::Jev, RawCode::Http(529)).unwrap();
    assert_eq!(
        row.name, "Overloaded",
        "529 must hit Overloaded before the 5xx row"
    );
}

#[test]
fn unknown_is_resent_only_when_idempotent_or_opted_in() {
    let unknown = ExecutionCertainty::Unknown;
    let policy = ResendPolicy::NONE.allow(Operation::SendMessage);
    assert!(policy.allows(Operation::SendMessage) && !policy.allows(Operation::JevInfer));
    for op in Operation::ALL {
        let expected = op.idempotent() || op == Operation::SendMessage;
        assert_eq!(
            retry::may_resend(op, unknown, RetryClass::Policy, policy),
            expected,
            "{}",
            op.name()
        );
        assert!(retry::may_resend(
            op,
            ExecutionCertainty::NotTransmitted,
            RetryClass::Never,
            ResendPolicy::NONE
        ));
        assert!(!retry::may_resend(
            op,
            ExecutionCertainty::Completed,
            RetryClass::Eligible,
            policy
        ));
        assert!(!retry::may_resend(
            op,
            ExecutionCertainty::RemoteRejected,
            RetryClass::Never,
            policy
        ));
    }
    assert!(!retry::may_resend(
        Operation::JevInfer,
        unknown,
        RetryClass::Policy,
        ResendPolicy::NONE
    ));
}

#[test]
fn a_full_queue_refuses_without_taking_a_permit() {
    let mut ex = Executor::new(config(1, 1), 3);
    let job = Job {
        op: Operation::JevInfer,
        deadline: 10,
    };
    let ids: Vec<RequestId> = (0..3).map(|_| ex.register(job).unwrap()).collect();
    assert!(ex.register(job).is_err(), "the table has a fixed capacity");
    let mut trace = Vec::new();
    for &id in &ids {
        ex.arrive(id, 0, &mut Silent, &mut trace).unwrap();
    }
    assert!(
        ex.arrive(ids[0], 0, &mut Silent, &mut trace).is_err(),
        "a request arrives once"
    );
    assert_eq!(ex.free_permits(), 0);
    assert!(ex.is_pending(ids[0]) && ex.is_pending(ids[1]) && !ex.is_pending(ids[2]));
    let refused = (
        2,
        Outcome::ResourceExhausted,
        ExecutionCertainty::NotTransmitted,
    );
    assert_eq!(finishes(&trace), vec![refused]);
}

#[test]
fn deadline_and_cancellation_end_at_that_tick_and_release() {
    let mut ex = Executor::new(config(2, 0), 2);
    let a = ex
        .register(Job {
            op: Operation::JevInfer,
            deadline: 5,
        })
        .unwrap();
    let b = ex
        .register(Job {
            op: Operation::JevInfer,
            deadline: 50,
        })
        .unwrap();
    let mut trace = Vec::new();
    for id in [a, b] {
        ex.arrive(id, 0, &mut Silent, &mut trace).unwrap();
    }
    ex.cancel(b).unwrap();
    for tick in 1..=5 {
        for id in [a, b] {
            if ex.is_pending(id) {
                ex.poll(id, tick, &mut Silent, &mut trace).unwrap();
            }
        }
    }
    let ended: Vec<(Tick, usize)> = trace
        .iter()
        .filter(|r| matches!(r.event, Event::Finish { .. }))
        .map(|r| (r.at, r.request.get()))
        .collect();
    assert_eq!(ended, vec![(1, 1), (5, 0)]);
    let unknown = ExecutionCertainty::Unknown;
    assert_eq!(
        finishes(&trace),
        vec![
            (1, Outcome::Cancelled, unknown),
            (0, Outcome::DeadlineExceeded, unknown)
        ]
    );
    assert_eq!(ex.free_permits(), 2, "permits conserved");
    assert_eq!(Outcome::Cancelled.name(), "Cancelled");
    assert_eq!(a.get(), 0);
}

/// RFC-0012: a request whose deadline passes in the queue leaves it, and only it; the others
/// keep their places and start when a permit frees. The seeded simulator gives every request
/// the same relative deadline, so the oldest queued request always expires first and this case
/// never arises there (RFC-0016, "As built").
#[test]
fn a_request_expiring_in_the_queue_leaves_the_rest_queued_in_order() {
    let mut ex = Executor::new(config(1, 2), 3);
    let job = |deadline| Job {
        op: Operation::JevInfer,
        deadline,
    };
    let (a, b, c) = (
        ex.register(job(50)).unwrap(),
        ex.register(job(3)).unwrap(),
        ex.register(job(40)).unwrap(),
    );
    let mut trace = Vec::new();
    for id in [a, b, c] {
        ex.arrive(id, 0, &mut Silent, &mut trace).unwrap();
    }
    for tick in 1..=5 {
        if tick == 4 {
            ex.cancel(a).unwrap();
        }
        for id in [a, b, c] {
            if ex.is_pending(id) {
                ex.poll(id, tick, &mut Silent, &mut trace).unwrap();
            }
        }
    }
    let permits: Vec<(Tick, usize)> = trace
        .iter()
        .filter(|r| matches!(r.event, Event::Permit))
        .map(|r| (r.at, r.request.get()))
        .collect();
    assert_eq!(
        permits,
        vec![(0, 0), (4, 2)],
        "the expired request left; the next one started"
    );
    assert_eq!(
        finishes(&trace),
        vec![
            (
                1,
                Outcome::DeadlineExceeded,
                ExecutionCertainty::NotTransmitted
            ),
            (0, Outcome::Cancelled, ExecutionCertainty::Unknown),
        ]
    );
}

#[test]
fn an_unknown_inference_is_not_resent_but_a_rate_limit_is() {
    let mut ex = Executor::new(config(1, 0), 2);
    let infer = ex
        .register(Job {
            op: Operation::JevInfer,
            deadline: 9,
        })
        .unwrap();
    let mut trace = Vec::new();
    ex.arrive(infer, 0, &mut Answers(Reply::Decoded(500)), &mut trace)
        .unwrap();
    ex.poll(infer, 1, &mut Answers(Reply::Decoded(500)), &mut trace)
        .unwrap();
    assert_eq!(
        finishes(&trace),
        vec![(0, Outcome::Error, ExecutionCertainty::Unknown)]
    );
    let limited = ex
        .register(Job {
            op: Operation::JevInfer,
            deadline: 9,
        })
        .unwrap();
    let mut trace = Vec::new();
    ex.arrive(limited, 1, &mut Answers(Reply::Decoded(429)), &mut trace)
        .unwrap();
    for tick in 2..5 {
        if ex.is_pending(limited) {
            ex.poll(limited, tick, &mut Answers(Reply::Decoded(429)), &mut trace)
                .unwrap();
        }
    }
    let retries = trace
        .iter()
        .filter(|r| matches!(r.event, Event::Retry { .. }))
        .count();
    assert_eq!(retries, 2, "429 is resent up to max_attempts");
    assert_eq!(
        finishes(&trace),
        vec![(1, Outcome::Error, ExecutionCertainty::RemoteRejected)]
    );
    assert_eq!(ex.free_permits(), 1);
}

mod pool_and_timers {
    use core::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

    use crate::pool::{
        CloseReason, CredentialScope, Pool, PoolConfig, PoolError, PoolKey, Scheme, TlsProfile,
    };
    use crate::timeout::{TimeoutClass, Timeouts, Timer};

    fn key(credential: u32) -> PoolKey {
        PoolKey {
            scheme: Scheme::Https,
            host: "api.typesafe.ai".into(),
            port: 443,
            tls: TlsProfile(0),
            credential: CredentialScope(credential),
        }
    }

    fn pool(in_flight: u32) -> Pool {
        Pool::new(PoolConfig {
            max_per_key: NonZeroUsize::new(1).unwrap(),
            max_in_flight: NonZeroU32::new(in_flight).unwrap(),
            idle_expiry: NonZeroU64::new(3).unwrap(),
            max_connections: NonZeroUsize::new(2).unwrap(),
        })
    }

    #[test]
    fn a_connection_never_crosses_credential_scopes() {
        let mut p = pool(1);
        assert!(!key(0).reusable_for(&key(1)) && key(0).reusable_for(&key(0)));
        let a = p.checkout(&key(0)).unwrap();
        assert!(a.fresh);
        assert_eq!(p.checkin(a, 1, true), Ok(None));
        let b = p.checkout(&key(1)).unwrap();
        assert!(
            b.fresh && b.conn != a.conn,
            "scope 1 gets its own connection"
        );
        let again = p.checkout(&key(0)).unwrap();
        assert_eq!((again.conn, again.fresh), (a.conn, false));
        assert_eq!(
            p.checkout(&key(0)),
            Err(PoolError::Saturated),
            "one per key, one in flight"
        );
        assert_eq!(p.open_connections(), 2);
        assert_eq!(b.conn.get(), 1);
    }

    #[test]
    fn idle_connections_expire_and_unfit_ones_drain() {
        let mut p = pool(2);
        let a = p.checkout(&key(0)).unwrap();
        let b = p.checkout(&key(0)).unwrap();
        assert_eq!(a.conn, b.conn, "two requests share one connection");
        assert_eq!(
            p.checkin(a, 1, false),
            Ok(None),
            "the other request is still in flight"
        );
        assert!(
            p.checkout(&key(0)).is_err(),
            "a draining connection takes nothing new"
        );
        assert_eq!(p.checkin(b, 2, true), Ok(Some(CloseReason::Unfit)));
        assert_eq!(p.checkin(b, 2, true), Err(PoolError::UnknownLease));
        let c = p.checkout(&key(0)).unwrap();
        assert_eq!(p.checkin(c, 3, true), Ok(None));
        let mut closed = Vec::new();
        p.expire(5, &mut closed);
        assert!(closed.is_empty(), "idle for 2 of 3 ticks");
        p.expire(6, &mut closed);
        assert_eq!(closed, vec![(c.conn, CloseReason::Idle)]);
        assert_eq!(p.open_connections(), 0);
    }

    fn limits() -> Timeouts {
        let n = |v| NonZeroU64::new(v).unwrap();
        Timeouts {
            connect: n(2),
            tls: n(3),
            response_header: n(4),
            total: n(30),
            stream_idle: n(5),
        }
    }

    #[test]
    fn each_class_fires_at_its_instant_and_comments_reset_nothing() {
        let mut t = Timer::start(limits(), 0);
        assert_eq!(t.deadline(), Some((2, TimeoutClass::Connect)));
        t.connected(1, true);
        assert_eq!(t.deadline(), Some((4, TimeoutClass::Tls)));
        t.handshaken(2);
        assert_eq!(t.expired(5), None);
        assert_eq!(t.expired(6), Some(TimeoutClass::ResponseHeader));
        t.headers(3);
        t.event(4);
        for tick in 5..9 {
            t.comment(tick);
        }
        assert_eq!(t.expired(8), None);
        assert_eq!(
            t.expired(9),
            Some(TimeoutClass::StreamIdle),
            "comments do not reset stream idle"
        );
        t.finish();
        assert_eq!(t.deadline(), None);
        let mut slow = Timer::start(limits(), 0);
        slow.connected(0, false);
        slow.headers(1);
        for tick in (2..40).step_by(4) {
            slow.event(tick);
        }
        assert_eq!(slow.deadline(), Some((30, TimeoutClass::Total)));
        assert_eq!(TimeoutClass::StreamIdle.name(), "stream_idle");
    }
}
