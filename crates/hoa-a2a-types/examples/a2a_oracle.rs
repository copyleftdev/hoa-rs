//! Lifecycle oracle for `tools/a2a_diff.py` (RFC-0008). One answer line per input line:
//! - `clauses` → `ID DIAGNOSTIC` pairs joined by ` | `;
//! - `transition CURRENT PROPOSED` → `ok`, the clause's diagnostic, or `unknown_state`;
//! - `stream TOKEN...` with tokens `M`, `A`, `T:STATE`, `U:STATE` → the outcome name, the
//!   clause's diagnostic, or `unknown_state`;
//! - `wire MESSAGE JSON` → `ok ENCODED` or `refused CODE PATH` (HOA-018).

use std::io::{self, BufRead, Write};

use hoa_a2a_types::lifecycle::{Clause, TaskState, validate_transition};
use hoa_a2a_types::stream::{StreamCheck, StreamItem};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::ResourceLimits;

fn clauses() -> String {
    Clause::ALL
        .iter()
        .map(|c| format!("{} {}", c.id(), c.diagnostic()))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn transition(fields: &[&str]) -> String {
    let [current, proposed] = fields else {
        return "bad-line".into();
    };
    match (
        TaskState::from_wire(current),
        TaskState::from_wire(proposed),
    ) {
        (Some(c), Some(p)) => match validate_transition(c, p) {
            Ok(()) => "ok".into(),
            Err(clause) => clause.diagnostic().into(),
        },
        _ => "unknown_state".into(),
    }
}

fn item(token: &str) -> Option<StreamItem> {
    match token {
        "M" => Some(StreamItem::Message),
        "A" => Some(StreamItem::Other),
        _ => {
            let (kind, state) = token.split_once(':')?;
            let state = TaskState::from_wire(state)?;
            match kind {
                "T" => Some(StreamItem::Task(state)),
                "U" => Some(StreamItem::StatusUpdate(state)),
                _ => None,
            }
        }
    }
}

fn stream(tokens: &[&str]) -> String {
    let mut check = StreamCheck::new();
    for token in tokens {
        let Some(next) = item(token) else {
            return "unknown_state".into();
        };
        if let Err(clause) = check.push(next) {
            return clause.diagnostic().into();
        }
    }
    match check.close() {
        Ok(outcome) => outcome.name().into(),
        Err(clause) => clause.diagnostic().into(),
    }
}

fn wire(rest: &str) -> String {
    let Some((message, raw)) = rest.split_once(' ') else {
        return "bad-line".into();
    };
    match A2aObject::decode(message, raw.as_bytes(), ResourceLimits::JEV_REQUEST) {
        Ok(object) => format!("ok {}", String::from_utf8_lossy(&object.encode())),
        Err(e) => format!("refused {} {}", e.code.name(), e.path),
    }
}

pub(crate) fn answer(line: &str) -> String {
    if let Some(rest) = line.strip_prefix("wire ") {
        return wire(rest);
    }
    let fields: Vec<&str> = line.split(' ').filter(|f| !f.is_empty()).collect();
    match fields.split_first() {
        Some((&"clauses", [])) => clauses(),
        Some((&"transition", rest)) => transition(rest),
        Some((&"stream", rest)) => stream(rest),
        _ => "bad-line".into(),
    }
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        writeln!(out, "{}", answer(&line))?;
    }
    out.flush()
}
