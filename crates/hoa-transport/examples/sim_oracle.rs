//! The Rust simulator (RFC-0016, HOA-042) for `tools/sim_diff.py`. It drives the production
//! executor with the reference model's seeded workload and faults (`tools/ref/sim.py`).
//!
//! Reads lines of `REQUESTS HORIZON DEADLINE MAX_INFLIGHT MAX_QUEUED MAX_ATTEMPTS JUMP_ONE_IN
//! MAX_JUMP POLICY FIRST COUNT`, where POLICY is a comma-separated list of operation names (or `-`). Writes one line per
//! seed, `COUNT` per input line: Python's `json.dumps(trace, separators=(",", ":"))` of that
//! seed's trace. Nothing here
//! reads a clock or OS randomness: a run is a function of its seed and configuration.

use core::num::{NonZeroU32, NonZeroUsize};
use std::io::{self, BufRead, Write};

use hoa_transport::executor::{
    Begin, Config, Event, Executor, Job, Peer, Record, Reply, RequestId, Tick,
};
use hoa_transport::retry::{Operation, ResendPolicy};

const MASK: u64 = u64::MAX;

/// SplitMix64, as `tools/ref/prng.py` defines it.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, n) by rejection. A draw is rejected with probability below n / 2^64, so
    /// 64 draws bound the loop; running out means the generator is broken.
    fn below(&mut self, n: u64) -> Option<u64> {
        let limit = MASK.checked_sub(MASK.checked_rem(n)?)?;
        (0..64)
            .map(|_| self.next())
            .find(|v| *v < limit)
            .map(|v| v % n)
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        let n = u64::try_from(items.len()).ok()?;
        items.get(usize::try_from(self.below(n)?).ok()?).copied()
    }
}

/// The model's faults, sorted by name as the reference draws them: (name, status, ticks).
const FAULTS: [(&str, Option<u16>, Option<u64>); 12] = [
    ("malformed_body", Some(200), Some(2)),
    ("malformed_headers", None, Some(2)),
    ("ok", Some(200), Some(2)),
    ("overloaded", Some(529), Some(1)),
    ("partial_write", None, Some(1)),
    ("rate_limited", Some(429), Some(1)),
    ("refuse_connect", None, Some(1)),
    ("reset_after_write", None, Some(2)),
    ("server_error", Some(500), Some(2)),
    ("stall", None, None),
    ("tls_rejected", None, Some(1)),
    ("truncated_body", Some(200), Some(2)),
];
/// Indices into FAULTS, for drawing one.
const FAULT_INDICES: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
/// Faults that end before a byte is written.
const NOT_SENT: [&str; 2] = ["refuse_connect", "tls_rejected"];
/// Faults whose answer has a status but a body that cannot be read.
const UNDECODABLE: [&str; 2] = ["malformed_body", "truncated_body"];
const OPS: [Operation; 4] = [
    Operation::JevInfer,
    Operation::SendMessage,
    Operation::GetTask,
    Operation::JevListModels,
];

struct Settings {
    requests: u64,
    horizon: u64,
    deadline: u64,
    jump_one_in: u64,
    max_jump: u64,
    config: Config,
}

struct Planned {
    arrival: Tick,
    arrived: bool,
    cancel: Option<Tick>,
    cancelled: bool,
    faults: Vec<usize>,
    done_at: Option<Tick>,
    fault: usize,
}

struct SimPeer {
    plans: Vec<Planned>,
}

impl Peer for SimPeer {
    fn begin(&mut self, request: RequestId, attempt: u32, now: Tick) -> Begin {
        let Some(plan) = self.plans.get_mut(request.get()) else {
            return Begin {
                label: "unplanned",
                wrote: false,
            };
        };
        let index = usize::try_from(attempt.saturating_sub(1)).unwrap_or(usize::MAX);
        let fault = plan.faults.get(index).copied().unwrap_or(usize::MAX);
        let Some((name, _, delay)) = FAULTS.get(fault).copied() else {
            return Begin {
                label: "unplanned",
                wrote: false,
            };
        };
        plan.fault = fault;
        plan.done_at = delay.map(|d| now + d);
        Begin {
            label: name,
            wrote: !NOT_SENT.contains(&name),
        }
    }

    fn reply(&mut self, request: RequestId, now: Tick) -> Option<Reply> {
        let plan = self.plans.get(request.get())?;
        if plan.done_at.is_none_or(|t| now < t) {
            return None;
        }
        let (name, status, _) = FAULTS.get(plan.fault).copied()?;
        Some(match status {
            Some(s) if UNDECODABLE.contains(&name) => Reply::Undecodable(s),
            Some(s) => Reply::Decoded(s),
            None => Reply::Closed,
        })
    }
}

fn workload(rng: &mut SplitMix64, s: &Settings) -> Option<(Vec<Planned>, Vec<Job>)> {
    let (mut plans, mut jobs) = (Vec::new(), Vec::new());
    for _ in 0..s.requests {
        let arrival = rng.below(s.horizon / 2)?;
        let attempts = s.config.max_attempts.get();
        let faults = (0..attempts)
            .map(|_| rng.pick(&FAULT_INDICES))
            .collect::<Option<Vec<usize>>>()?;
        let cancel = if rng.below(8)? == 0 {
            Some(arrival + 1 + rng.below(6)?)
        } else {
            None
        };
        let op = rng.pick(&OPS)?;
        let deadline = arrival + 1 + rng.below(s.deadline)?;
        plans.push(Planned {
            arrival,
            arrived: false,
            cancel,
            cancelled: false,
            faults,
            done_at: None,
            fault: 0,
        });
        jobs.push(Job { op, deadline });
    }
    Some((plans, jobs))
}

/// The ticks the clock is read at, as the reference draws them: after one reading in
/// `jump_one_in`, the clock jumps 1 to `max_jump` ticks further. Each reading advances at least
/// one tick, so there are at most `horizon` of them.
fn ticks(rng: &mut SplitMix64, s: &Settings) -> Option<Vec<Tick>> {
    let mut out = Vec::new();
    let mut tick = 0;
    for _ in 0..s.horizon {
        if tick >= s.horizon {
            break;
        }
        out.push(tick);
        let jump = if rng.below(s.jump_one_in)? == 0 {
            1 + rng.below(s.max_jump)?
        } else {
            0
        };
        tick += 1 + jump;
    }
    Some(out)
}

/// Where the clock jumped: (trace length when it jumped, tick it left, tick it landed on).
type Jump = (usize, Tick, Tick);

fn run(seed: u64, s: &Settings) -> Option<(Vec<Record>, usize, Vec<Jump>, Tick)> {
    let mut rng = SplitMix64(seed);
    let (plans, jobs) = workload(&mut rng, s)?;
    let readings = ticks(&mut rng, s)?;
    let mut ex = Executor::new(s.config, jobs.len());
    let ids = jobs
        .into_iter()
        .map(|j| ex.register(j).ok())
        .collect::<Option<Vec<_>>>()?;
    let mut peer = SimPeer { plans };
    let (mut trace, mut jumps) = (Vec::new(), Vec::new());
    for (index, &tick) in readings.iter().enumerate() {
        for &id in &ids {
            let plan = peer.plans.get_mut(id.get())?;
            let arrive = !plan.arrived && plan.arrival <= tick;
            let cancel = !plan.cancelled && plan.cancel.is_some_and(|c| c <= tick);
            plan.arrived |= arrive;
            plan.cancelled |= cancel;
            if arrive {
                ex.arrive(id, tick, &mut peer, &mut trace).ok()?;
            }
            if cancel {
                ex.cancel(id).ok()?;
            }
        }
        for &id in &ids {
            if ex.is_pending(id) {
                ex.poll(id, tick, &mut peer, &mut trace).ok()?;
            }
        }
        match readings.get(index + 1) {
            Some(&next) if next > tick + 1 => jumps.push((trace.len(), tick, next)),
            _ => {}
        }
    }
    let last = readings.last().copied().unwrap_or(0);
    Some((trace, ex.free_permits(), jumps, last))
}

fn json(trace: &[Record], jumps: &[Jump], end: Tick, free: usize) -> String {
    let mut out = String::from("[");
    let mut pending = jumps.iter().peekable();
    for (index, r) in trace.iter().enumerate() {
        while let Some((_, from, to)) = pending.next_if(|j| j.0 == index) {
            out.push_str(&format!("[{from},\"jump\",{to}],"));
        }
        let (at, id) = (r.at, r.request.get());
        let item = match r.event {
            Event::Permit => format!("[{at},\"permit\",{id}]"),
            Event::Alloc => format!("[{at},\"alloc\",{id}]"),
            Event::Queued => format!("[{at},\"queued\",{id}]"),
            Event::Release => format!("[{at},\"release\",{id}]"),
            Event::Attempt { attempt, label } => {
                format!("[{at},\"attempt\",{id},{attempt},\"{label}\"]")
            }
            Event::Write { attempt } => format!("[{at},\"write\",{id},{attempt}]"),
            Event::Response { status, decoded } => {
                let how = if decoded { "decoded" } else { "undecodable" };
                format!("[{at},\"response\",{id},{status},\"{how}\"]")
            }
            Event::Retry { attempt, certainty } => {
                format!("[{at},\"retry\",{id},{attempt},\"{certainty}\"]")
            }
            Event::Finish {
                outcome,
                certainty,
                cancel: None,
            } => format!(
                "[{at},\"finish\",{id},\"{}\",\"{certainty}\"]",
                outcome.name()
            ),
            Event::Finish {
                outcome,
                certainty,
                cancel: Some(cancel),
            } => format!(
                "[{at},\"finish\",{id},\"{}\",\"{certainty}\",\"{cancel}\"]",
                outcome.name()
            ),
        };
        out.push_str(&item);
        out.push(',');
    }
    for (_, from, to) in pending {
        out.push_str(&format!("[{from},\"jump\",{to}],"));
    }
    out.push_str(&format!("[{end},\"end\",{free}]]"));
    out
}

fn settings(line: &str) -> Option<(Settings, u64, u64)> {
    let f: Vec<&str> = line.split(' ').collect();
    let [
        req,
        hor,
        dl,
        inflight,
        queued,
        attempts,
        jump_one_in,
        max_jump,
        policy,
        first,
        count,
    ] = f.as_slice()
    else {
        return None;
    };
    let mut resend = ResendPolicy::NONE;
    for name in policy.split(',').filter(|n| *n != "-") {
        resend = resend.allow(Operation::ALL.into_iter().find(|op| op.name() == name)?);
    }
    let config = Config {
        max_inflight: NonZeroUsize::new(inflight.parse().ok()?)?,
        max_queued: queued.parse().ok()?,
        max_attempts: NonZeroU32::new(attempts.parse().ok()?)?,
        policy: resend,
    };
    let s = Settings {
        requests: req.parse().ok()?,
        horizon: hor.parse().ok()?,
        deadline: dl.parse().ok()?,
        jump_one_in: jump_one_in.parse().ok()?,
        max_jump: max_jump.parse().ok()?,
        config,
    };
    Some((s, first.parse().ok()?, count.parse().ok()?))
}

pub(crate) fn trace(line: &str) -> String {
    let Some((s, first, count)) = settings(line) else {
        return "bad-settings".into();
    };
    let mut lines = Vec::new();
    for seed in first..first.saturating_add(count) {
        // Each seed runs twice; a difference means the simulation is not a function of its seed.
        let text = match (run(seed, &s), run(seed, &s)) {
            (Some(a), Some(b)) if a == b => json(&a.0, &a.2, a.3, a.1),
            (Some(_), Some(_)) => "trace-not-reproducible".into(),
            _ => "run-failed".into(),
        };
        lines.push(text);
    }
    lines.join("\n")
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(out, "{}", trace(&line?))?;
    }
    out.flush()
}
