//! Answers `tools/a2a_diff.py`, one line per line:
//! - `feed HEX,HEX,...` (the chunks of one SSE stream) → one `INDEX:DUP:PROBLEM:HEXDATA` per
//!   delivery, space-separated, `-` for none, then `error NAME` if the feed stopped (HOA-024);
//! - `select BINDING CARD` → `url URL`, `none`, or `refused CODE` (HOA-019);
//! - `payload CARD` → `ok HEX` (what a signature covers) or `refused CODE` (HOA-051);
//! - `jcs JSON` → `ok HEX` (RFC 8785 form) or `refused CODE` (HOA-051);
//! - `reply SENT HEX` → `ok HEX` (the reply's `result`, encoded) or `refused` (HOA-043).

use std::io::{self, BufRead, Write};

use core::num::NonZeroUsize;

use hoa_a2a_client::feed::{EventFeed, FeedError, FeedLimits};
use hoa_a2a_client::reply_result;
use hoa_a2a_client::version::{Binding, select_interface};
use hoa_a2a_types::signing;
use hoa_a2a_types::wire::A2aObject;
use hoa_codec::sse::SseLimits;
use hoa_core::ResourceLimits;
use hoa_core::json;

const LIMITS: FeedLimits = FeedLimits {
    sse: SseLimits {
        max_event_bytes: 1 << 20,
        max_stream_buffer_bytes: 1 << 20,
    },
    json: ResourceLimits::JEV_REQUEST,
    max_events: NonZeroUsize::MAX,
};

fn hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    digits
        .chunks(2)
        .map(|pair| {
            let s = core::str::from_utf8(pair).ok()?;
            u8::from_str_radix(s, 16).ok().filter(|_| pair.len() == 2)
        })
        .collect()
}

fn feed(rest: &str) -> String {
    let mut stream = EventFeed::new(LIMITS);
    let mut out = Vec::new();
    let mut stopped = None;
    for chunk in rest.split(',') {
        let Some(bytes) = hex(chunk) else {
            return "bad-line".into();
        };
        if let Err(e) = stream.feed(&bytes, &mut out) {
            stopped = Some(e);
            break;
        }
    }
    let mut line = String::new();
    for d in &out {
        let dup = d.duplicate_of.map_or_else(|| "-".into(), |i| i.to_string());
        let problem = d.problem.map_or("-", |p| p.name());
        let data: String = d.data.bytes().map(|b| format!("{b:02x}")).collect();
        line.push_str(&format!("{}:{dup}:{problem}:{data} ", d.index));
    }
    match stopped {
        Some(FeedError::Sse(e)) => line.push_str(&format!("error {}", e.code.name())),
        Some(FeedError::TooManyEvents) => line.push_str("error too_many_events"),
        None => line.push_str("end"),
    }
    line
}

fn select(rest: &str) -> String {
    let Some((binding, card)) = rest.split_once(' ') else {
        return "bad-line".into();
    };
    let binding = match binding {
        "JSONRPC" => Binding::JsonRpc,
        "HTTP+JSON" => Binding::HttpJson,
        "GRPC" => Binding::Grpc,
        _ => return "bad-line".into(),
    };
    match A2aObject::decode("AgentCard", card.as_bytes(), ResourceLimits::JEV_REQUEST) {
        Ok(card) => {
            select_interface(&card, binding).map_or_else(|| "none".into(), |u| format!("url {u}"))
        }
        Err(e) => format!("refused {}", e.code.name()),
    }
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn payload(card: &str) -> String {
    match A2aObject::decode("AgentCard", card.as_bytes(), ResourceLimits::JEV_REQUEST) {
        Ok(card) => {
            signing::payload(&card).map_or_else(|| "none".into(), |p| format!("ok {}", hex_of(&p)))
        }
        Err(e) => format!("refused {}", e.code.name()),
    }
}

fn jcs(raw: &str) -> String {
    match json::decode(raw.as_bytes(), ResourceLimits::JEV_REQUEST) {
        Ok(value) => format!("ok {}", hex_of(&json::canonical(&value))),
        Err(e) => format!("refused {}", e.code.name()),
    }
}

fn reply(rest: &str) -> String {
    let Some((sent, raw)) = rest.split_once(' ') else {
        return "bad-line".into();
    };
    let (Ok(sent), Some(raw)) = (sent.parse::<u64>(), hex(raw)) else {
        return "bad-line".into();
    };
    match reply_result(&raw, sent, 1 << 20) {
        Some(result) => format!("ok {}", hex_of(&json::encode(&result))),
        None => "refused".into(),
    }
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let answer = if let Some(rest) = line.strip_prefix("feed ") {
            feed(rest)
        } else if let Some(rest) = line.strip_prefix("select ") {
            select(rest)
        } else if let Some(rest) = line.strip_prefix("payload ") {
            payload(rest)
        } else if let Some(rest) = line.strip_prefix("jcs ") {
            jcs(rest)
        } else if let Some(rest) = line.strip_prefix("reply ") {
            reply(rest)
        } else {
            "bad-line".into()
        };
        writeln!(out, "{answer}")?;
    }
    out.flush()
}
