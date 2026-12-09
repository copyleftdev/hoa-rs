//! Differential oracle for `tools/rust_diff.py` (HOA-011, HOA-015).
//!
//! Reads one hex-encoded document per line and writes one line per document: `reject CODE`,
//! or `accept CANONICAL`. CANONICAL is Python's `json.dumps(..., ensure_ascii=True,
//! separators=(",", ":"))` of the value with each string prefixed `S` and each number written
//! as the string `N<16 hex digits of its IEEE-754 bits>:<wire text>`, so the comparison sees
//! member order, every key, every string and every number's bits and wire text.

#[allow(dead_code)]
#[path = "support/canon.rs"]
mod canon;

use std::io::{self, BufRead, Write};

use canon::{canonical, unhex};
use hoa_core::ResourceLimits;
use hoa_core::json;

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let Some(raw) = unhex(&line) else {
            writeln!(out, "bad-hex")?;
            continue;
        };
        match json::decode(&raw, ResourceLimits::JEV_REQUEST) {
            Ok(value) => writeln!(out, "accept {}", canonical(&value))?,
            Err(error) => writeln!(out, "reject {}", error.code.name())?,
        }
    }
    out.flush()
}
