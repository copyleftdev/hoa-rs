//! Error-map oracle for `tools/exec_diff.py` (HOA-035). One answer line per input line:
//! - `table` → every row, `SOURCE NAME JSONRPC HTTP KIND CERTAINTY RETRY` (`-` where a row has no
//!   such code), rows joined by ` | `;
//! - `SOURCE rpc|http CODE` → `KIND CODE`: the mapped kind and the raw code as kept;
//! - `cancel RESET SENT CANCELED` (each `0` or `1`) → the cancellation outcome (HOA-031);
//! - `resend OP CERTAINTY CLASS [POLICY_OP…]` → `1` if the classifier may resend, else `0`, with
//!   each listed operation opted in, in order (RFC-0013);
//! - `certainty NAME` → `1` if that certainty may be resent without a policy, else `0`.

use std::io::{self, BufRead, Write};

use hoa_core::{CancelEvidence, CancelOutcome, ExecutionCertainty};
use hoa_transport::error_map::{self, Match, ROWS, RawCode, RetryClass, Source};
use hoa_transport::retry::{Operation, ResendPolicy, may_resend};

fn codes(m: Match) -> (String, String) {
    match m {
        Match::JsonRpc(c) => (c.to_string(), "-".into()),
        Match::Http(h) => ("-".into(), h.to_string()),
        Match::JsonRpcOrHttp(c, h) => (c.to_string(), h.to_string()),
        Match::Http5xx => ("-".into(), "5xx".into()),
    }
}

fn source(name: &str) -> Option<Source> {
    [Source::A2a, Source::JsonRpc, Source::A2aHttp, Source::Jev]
        .into_iter()
        .find(|s| s.name() == name)
}

fn map(line: &str) -> Option<String> {
    let f: Vec<&str> = line.split(' ').collect();
    let [src, how, code] = f.as_slice() else {
        return None;
    };
    let raw = match *how {
        "rpc" => RawCode::JsonRpc(code.parse().ok()?),
        "http" => RawCode::Http(code.parse().ok()?),
        _ => return None,
    };
    let mapped = error_map::to_error(source(src)?, raw);
    let kept = match mapped.raw {
        RawCode::JsonRpc(c) => c.to_string(),
        RawCode::Http(h) => h.to_string(),
    };
    Some(format!("{} {kept}", mapped.kind.name()))
}

fn table() -> String {
    let mut rows = Vec::new();
    for row in &ROWS {
        let (rpc, http) = codes(row.matches);
        let (src, kind, cert) = (row.source.name(), row.kind.name(), row.certainty.name());
        rows.push(format!(
            "{src} {} {rpc} {http} {kind} {cert} {}",
            row.name,
            row.retry.name()
        ));
    }
    rows.join(" | ")
}

fn cancel(line: &str) -> Option<String> {
    let flags: Vec<bool> = line.split(' ').skip(1).map(|f| f == "1").collect();
    let [reset, cancel_sent, canceled_task] = flags.as_slice() else {
        return None;
    };
    let evidence = CancelEvidence {
        reset: *reset,
        cancel_sent: *cancel_sent,
        canceled_task: *canceled_task,
    };
    Some(CancelOutcome::from_evidence(evidence).name().into())
}

fn certainty(name: &str) -> Option<ExecutionCertainty> {
    ExecutionCertainty::ALL
        .into_iter()
        .find(|c| c.name() == name)
}

fn operation(name: &str) -> Option<Operation> {
    Operation::ALL.into_iter().find(|o| o.name() == name)
}

fn flag(yes: bool) -> String {
    if yes { "1" } else { "0" }.into()
}

fn resend(line: &str) -> Option<String> {
    let f: Vec<&str> = line.split(' ').collect();
    let [_, op, cert, class, opted @ ..] = f.as_slice() else {
        return None;
    };
    let class = match *class {
        "never" => RetryClass::Never,
        "eligible" => RetryClass::Eligible,
        "policy" => RetryClass::Policy,
        _ => return None,
    };
    let mut policy = ResendPolicy::NONE;
    for name in opted {
        policy = policy.allow(operation(name)?);
    }
    Some(flag(may_resend(
        operation(op)?,
        certainty(cert)?,
        class,
        policy,
    )))
}

pub(crate) fn answer(line: &str) -> String {
    let text = if line == "table" {
        Some(table())
    } else if line.starts_with("cancel ") {
        cancel(line)
    } else if line.starts_with("resend ") {
        resend(line)
    } else if let Some(name) = line.strip_prefix("certainty ") {
        certainty(name).map(|c| flag(c.resend_without_policy()))
    } else {
        map(line)
    };
    text.unwrap_or_else(|| "bad-line".into())
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(out, "{}", answer(&line?))?;
    }
    out.flush()
}
