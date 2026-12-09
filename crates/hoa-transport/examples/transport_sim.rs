//! Seeded-scenario driver for `tools/transport_diff.py` (RFC-0009: HOA-025, HOA-026). Python
//! draws each scenario; this runs the production pool or timer over it on a simulated clock and
//! writes the trace as JSON. Python judges the trace on its own, so the code never grades itself.
//!
//! Lines:
//! - `pool PER_KEY IN_FLIGHT IDLE MAX_CONN KEYS OPS`: KEYS is `scheme/host/port/tls/cred,...`;
//!   OPS is `tick/key/hold/fit,...` (fit 1 or 0). Trace events: `open`, `reuse`, `saturated`,
//!   `release`, `close`.
//! - `timer CONNECT TLS HEADER TOTAL IDLE EVENTS`: EVENTS is `tick/kind,...` with kinds
//!   `connected`, `connected_tls`, `handshaken`, `headers`, `event`, `comment`, `done`. Trace
//!   events: each kind applied, then `timeout` with its class, or nothing if none fired.

use core::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::io::{self, BufRead, Write};

use hoa_transport::pool::{
    CloseReason, CredentialScope, Lease, Pool, PoolConfig, PoolKey, Scheme, TlsProfile,
};
use hoa_transport::timeout::{Timeouts, Timer};

fn num<T: core::str::FromStr>(text: &str) -> Option<T> {
    text.parse().ok()
}

fn key(text: &str) -> Option<PoolKey> {
    let f: Vec<&str> = text.split('/').collect();
    let [scheme, host, port, tls, cred] = f.as_slice() else {
        return None;
    };
    let scheme = match *scheme {
        "http" => Scheme::Http,
        "https" => Scheme::Https,
        _ => return None,
    };
    let (tls, credential) = (TlsProfile(num(tls)?), CredentialScope(num(cred)?));
    Some(PoolKey {
        scheme,
        host: (*host).into(),
        port: num(port)?,
        tls,
        credential,
    })
}

struct Use {
    at: u64,
    key: usize,
    hold: u64,
    fit: bool,
}

fn uses(text: &str) -> Option<Vec<Use>> {
    text.split(',')
        .map(|op| {
            let f: Vec<&str> = op.split('/').collect();
            let [at, key, hold, fit] = f.as_slice() else {
                return None;
            };
            Some(Use {
                at: num(at)?,
                key: num(key)?,
                hold: num(hold)?,
                fit: *fit == "1",
            })
        })
        .collect()
}

fn close_name(reason: CloseReason) -> &'static str {
    match reason {
        CloseReason::Idle => "idle",
        CloseReason::Unfit => "unfit",
    }
}

fn pool(f: &[&str]) -> Option<Vec<String>> {
    let [per_key, in_flight, idle, max_conn, keys, ops] = f else {
        return None;
    };
    let config = PoolConfig {
        max_per_key: NonZeroUsize::new(num(per_key)?)?,
        max_in_flight: NonZeroU32::new(num(in_flight)?)?,
        idle_expiry: NonZeroU64::new(num(idle)?)?,
        max_connections: NonZeroUsize::new(num(max_conn)?)?,
    };
    let keys = keys.split(',').map(key).collect::<Option<Vec<_>>>()?;
    let ops = uses(ops)?;
    let end = ops.iter().map(|u| u.at + u.hold).max()? + config.idle_expiry.get() + 1;
    let (mut pool, mut out, mut held) = (
        Pool::new(config),
        Vec::new(),
        Vec::<(u64, Lease, bool)>::new(),
    );
    let mut closed = Vec::new();
    for t in 0..=end {
        pool.expire(t, &mut closed);
        for (conn, why) in closed.drain(..) {
            out.push(format!(
                "[{t},\"close\",{},\"{}\"]",
                conn.get(),
                close_name(why)
            ));
        }
        for (_, lease, fit) in held.iter().filter(|(due, _, _)| *due == t) {
            out.push(format!(
                "[{t},\"release\",{},{}]",
                lease.conn.get(),
                u8::from(*fit)
            ));
            if let Some(why) = pool.checkin(*lease, t, *fit).ok()? {
                out.push(format!(
                    "[{t},\"close\",{},\"{}\"]",
                    lease.conn.get(),
                    close_name(why)
                ));
            }
        }
        held.retain(|(due, _, _)| *due != t);
        for u in ops.iter().filter(|u| u.at == t) {
            match pool.checkout(keys.get(u.key)?) {
                Ok(lease) => {
                    let how = if lease.fresh { "open" } else { "reuse" };
                    out.push(format!("[{t},\"{how}\",{},{}]", lease.conn.get(), u.key));
                    held.push((t + u.hold.max(1), lease, u.fit));
                }
                Err(_) => out.push(format!("[{t},\"saturated\",{}]", u.key)),
            }
        }
    }
    Some(out)
}

fn timer(f: &[&str]) -> Option<Vec<String>> {
    let [connect, tls, header, total, idle, events] = f else {
        return None;
    };
    let limits = Timeouts {
        connect: NonZeroU64::new(num(connect)?)?,
        tls: NonZeroU64::new(num(tls)?)?,
        response_header: NonZeroU64::new(num(header)?)?,
        total: NonZeroU64::new(num(total)?)?,
        stream_idle: NonZeroU64::new(num(idle)?)?,
    };
    let events: Vec<(u64, &str)> = events
        .split(',')
        .map(|e| e.split_once('/').and_then(|(t, k)| Some((num(t)?, k))))
        .collect::<Option<_>>()?;
    let end = events.iter().map(|e| e.0).max()? + limits.total.get() + 1;
    let (mut timer, mut out) = (Timer::start(limits, 0), Vec::new());
    for t in 0..=end {
        for (_, kind) in events.iter().filter(|e| e.0 == t) {
            match *kind {
                "connected" => timer.connected(t, false),
                "connected_tls" => timer.connected(t, true),
                "handshaken" => timer.handshaken(t),
                "headers" => timer.headers(t),
                "event" => timer.event(t),
                "comment" => timer.comment(t),
                "done" => timer.finish(),
                _ => return None,
            }
            out.push(format!("[{t},\"{kind}\"]"));
        }
        if let Some(class) = timer.expired(t) {
            out.push(format!("[{t},\"timeout\",\"{}\"]", class.name()));
            break;
        }
    }
    Some(out)
}

fn trace(line: &str) -> String {
    let f: Vec<&str> = line.split(' ').collect();
    let out = match f.split_first() {
        Some((&"pool", rest)) => pool(rest),
        Some((&"timer", rest)) => timer(rest),
        _ => None,
    };
    out.map_or_else(
        || "bad-line".into(),
        |events| format!("[{}]", events.join(",")),
    )
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(out, "{}", trace(&line?))?;
    }
    out.flush()
}
