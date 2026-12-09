//! Cancellation-safety oracle for `tools/cancel_check.py` (RFC-0017 property "cancellation
//! safety at every await point"; RFC-0011). One answer line per input line:
//! `SCENARIO DROP` → `polls=P end=completed|dropped closed=yes|no|none alive=N reuse=ok|fail`.
//!
//! The exchange runs against a local server joined in the same task. With `DROP` = 0 it runs to
//! the end; otherwise it is polled `DROP` times and dropped at its next wake, the await point it
//! was suspended at. The line reports whether the server then saw its socket close, how many
//! runtime tasks are still alive, and whether the same connector completes a fresh exchange.

use std::io::{self, BufRead, Write};

mod scenario;

use scenario::{Closed, End, case};

fn answer(line: &str) -> Option<String> {
    let mut fields = line.split(' ');
    let name = fields.next()?;
    let drop_at: u32 = fields.next()?.parse().ok()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .ok()?;
    let outcome = runtime.block_on(case(name, drop_at))?;
    let alive = runtime.metrics().num_alive_tasks();
    let end = match outcome.end {
        End::Completed => "completed",
        End::Dropped => "dropped",
    };
    let closed = match outcome.closed {
        Closed::Yes => "yes",
        Closed::No => "no",
        Closed::NotConnected => "none",
    };
    let reuse = if outcome.reused { "ok" } else { "fail" };
    Some(format!(
        "polls={} end={end} closed={closed} alive={alive} reuse={reuse}",
        outcome.polls
    ))
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let text = answer(&line).unwrap_or_else(|| "bad-line".into());
        writeln!(out, "{text}")?;
    }
    out.flush()
}
