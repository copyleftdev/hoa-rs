//! Differential oracle for `tools/rust_diff.py` (HOA-027, HOA-028). One stream per line:
//! `MAX_EVENT MAX_BUFFER HEX,HEX,...`, one hex field per chunk (an empty field is an empty
//! chunk). Writes `reject CODE`, or `accept JSON` where JSON is Python's
//! `json.dumps(events, ensure_ascii=True, separators=(",", ":"))` of the event data strings.

#[allow(dead_code)]
#[path = "../../hoa-core/examples/support/canon.rs"]
mod canon;

use std::io::{self, BufRead, Write};

use canon::{escape, unhex};
use hoa_codec::sse::{SseDecoder, SseLimits};

fn case(line: &str) -> String {
    let fields: Vec<&str> = line.split(' ').collect();
    let [event, buffer, chunks] = fields.as_slice() else {
        return "bad-line".into();
    };
    let (Ok(max_event_bytes), Ok(max_stream_buffer_bytes)) = (event.parse(), buffer.parse()) else {
        return "bad-line".into();
    };
    let mut decoder = SseDecoder::new(SseLimits {
        max_event_bytes,
        max_stream_buffer_bytes,
    });
    let mut events = Vec::new();
    for hex in chunks.split(',') {
        let Some(chunk) = unhex(hex) else {
            return "bad-hex".into();
        };
        if let Err(error) = decoder.feed(&chunk, &mut events) {
            return format!("reject {}", error.code.name());
        }
    }
    let mut out = String::from("accept [");
    for (i, event) in events.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        escape(&mut out, "", &event.data);
    }
    out.push(']');
    out
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(out, "{}", case(&line?))?;
    }
    out.flush()
}
