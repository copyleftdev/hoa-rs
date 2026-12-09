//! Differential oracle for `tools/rust_diff.py` (HOA-010..HOA-016). One case per line:
//!
//! - `req E HEX` gives `reject CODE` or `accept`;
//! - `resp E REQHEX MAX HEX` gives `badreq`, `reject CODE`, or `accept PROJECTION`.
//!
//! E is 1 to allow Box questions; built without `experimental-box`, every request is
//! validated as if E were 0. PROJECTION is the canonical JSON of the selector, the
//! returned model, `usage`, and each answer's typed fields in wire order with every number as
//! the 16 hex digits of its IEEE-754 bits. `tools/rust_diff.py` builds the same text from the
//! reference.

#[allow(dead_code)]
#[path = "../../hoa-core/examples/support/canon.rs"]
mod canon;

use core::fmt::Write as _;
use std::io::{self, BufRead, Write};

use canon::{canonical, escape, unhex};
use hoa_core::json::Value;
use hoa_jev_types::{
    Answer, Request, RequestOptions, Response, validate_request, validate_response,
};

fn bits(out: &mut String, value: f64) {
    let _ok = write!(out, "\"{:016x}\"", value.to_bits());
}

fn pairs(out: &mut String, items: &[(Box<str>, hoa_core::Probability)]) {
    out.push('[');
    for (i, (key, p)) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        escape(out, "", key);
        out.push(',');
        bits(out, p.get());
        out.push(']');
    }
    out.push(']');
}

fn answer(out: &mut String, a: &Answer) {
    match a {
        Answer::Noul { noul } => {
            out.push_str("[\"noul\",");
            bits(out, noul.get());
        }
        Answer::Choice {
            choice,
            probabilities,
            confidence,
        } => {
            out.push_str("[\"choice\",");
            escape(out, "", choice);
            out.push(',');
            pairs(out, probabilities);
            out.push(',');
            bits(out, confidence.get());
        }
        Answer::Score {
            score,
            probabilities,
            legend,
            confidence,
        } => {
            out.push_str("[\"score\",");
            bits(out, *score);
            out.push(',');
            pairs(out, probabilities);
            out.push(',');
            out.push_str(&canonical(&Value::Object(legend.clone())));
            out.push(',');
            bits(out, confidence.get());
        }
        #[cfg(feature = "experimental-box")]
        Answer::Box { edges, confidence } => {
            out.push_str("[\"box\",[");
            for (i, edge) in [edges.top, edges.bottom, edges.left, edges.right]
                .into_iter()
                .enumerate()
            {
                if i > 0 {
                    out.push(',');
                }
                bits(out, edge);
            }
            out.push_str("],");
            match confidence {
                Some(c) => bits(out, c.get()),
                None => out.push_str("null"),
            }
        }
        _ => out.push_str("[\"unknown\""),
    }
    out.push(']');
}

fn projection(r: &Response) -> String {
    let mut out = String::from("{\"requested\":");
    escape(&mut out, "", r.requested().as_str());
    out.push_str(",\"model\":");
    escape(&mut out, "", r.model().as_str());
    out.push_str(",\"usage\":");
    out.push_str(&canonical(&Value::Object(r.usage().clone())));
    out.push_str(",\"answers\":[");
    for (i, (name, a)) in r.answers().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        escape(&mut out, "", name.as_str());
        out.push(',');
        answer(&mut out, a);
        out.push(']');
    }
    out.push_str("]}");
    out
}

fn request(experimental: &str, hex: &str) -> Option<Result<Request, &'static str>> {
    // Without the feature a request may not opt in, so an opted-in line has no answer here.
    #[cfg(not(feature = "experimental-box"))]
    if experimental == "1" {
        return None;
    }
    let options = RequestOptions {
        #[cfg(feature = "experimental-box")]
        experimental_box: experimental == "1",
    };
    Some(validate_request(&unhex(hex)?, options).map_err(|r| r.code.name()))
}

pub(crate) fn case(line: &str) -> String {
    let fields: Vec<&str> = line.split(' ').collect();
    match fields.as_slice() {
        ["req", e, hex] => match request(e, hex) {
            Some(Ok(_)) => "accept".into(),
            Some(Err(code)) => format!("reject {code}"),
            None => "bad-hex".into(),
        },
        ["resp", e, req, max, hex] => {
            let (Some(Ok(request)), Ok(max), Some(raw)) =
                (request(e, req), max.parse(), unhex(hex))
            else {
                return "badreq".into();
            };
            match validate_response(&request, raw, max) {
                Ok(response) => format!("accept {}", projection(&response)),
                Err(refused) => format!("reject {}", refused.refusal.code.name()),
            }
        }
        _ => "bad-line".into(),
    }
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(out, "{}", case(&line?))?;
    }
    out.flush()
}
