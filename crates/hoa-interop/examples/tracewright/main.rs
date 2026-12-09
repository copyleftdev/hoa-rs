//! Tracewright: an incident review by agents, pairing Jev with vajra.
//!
//! A made-up shop has an outage: checkout fails for ten minutes. A tracer agent reviews the log
//! corpus with two MCP tool calls to vajra (<https://github.com/copyleftdev/vajra>), a
//! deterministic structural-analysis engine: `vajra_cascade` finds, on each component, the last
//! event before its first failure, and `vajra_drift` shows what changed between the quiet window
//! and the incident. An analyst asks Jev typed questions about every chain in one request: what
//! part it played (root cause, propagated, unrelated), how likely it is the root cause, what kind
//! of cause it was and how severe the incident was. The desk names the root cause by its own
//! rule, and a scribe agent streams the written review back over A2A, one section per artifact
//! chunk.
//!
//! The logs, services and people are fictional. Jev weighs evidence that vajra found; the desk's
//! rule decides, and a person owns the review.
//!
//! ```text
//! cargo run -p hoa-interop --example tracewright -- --recorded
//! cargo run -p hoa-interop --example tracewright -- --live KEY_FILE CA_BUNDLE VAJRA_MCP
//! ```
//!
//! `--recorded` replays Jev's response and vajra's tool replies, both recorded from a live run:
//! no key, no network, no vajra install, the same review every time. `--live` asks Jev itself
//! and starts `VAJRA_MCP` (the `vajra-mcp` binary) for the tool calls; `KEY_FILE` holds a
//! `TYPESAFE_API_KEY=` line and `CA_BUNDLE` the PEM roots to trust. Either mode takes
//! `--transcript PATH` to write the run as JSON; `--live` takes `--save PATH` for Jev's raw
//! response and `--save-tools PATH` for vajra's replies.
//!
//! The agents share one process: their A2A requests and replies are JSON-RPC documents handled
//! by `hoa_a2a_server::dispatch`, with no HTTP between them.

mod agents;
mod analyst;
mod desk;
mod evidence;
mod report;
mod tools;
mod wire;

use core::num::{NonZeroU64, NonZeroUsize};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use hoa_jev_client::{JevClient, typesafe_direct};
use hoa_transport::credentials::Credentials;
use hoa_transport::http1::{Connector, Limits};
use hoa_transport::timeout::Timeouts;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

/// Jev's answer to `analyst::request()`, recorded from a live run with `--live … --save`.
const RECORDED: &[u8] = include_bytes!("jev-response.json");

/// The live smoke run's limits (numbers.md): 30 s for every phase, 32 MiB of response.
fn limits() -> Limits {
    let total = NonZeroU64::new(30_000).unwrap_or(NonZeroU64::MIN);
    Limits {
        timeouts: Timeouts {
            connect: total,
            tls: total,
            response_header: total,
            total,
            stream_idle: total,
        },
        max_response_bytes: NonZeroUsize::new(32 << 20).unwrap_or(NonZeroUsize::MIN),
    }
}

fn key(path: &str) -> Result<Credentials, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let line = text
        .lines()
        .map(str::trim)
        .find_map(|l| {
            l.strip_prefix("export ")
                .unwrap_or(l)
                .strip_prefix("TYPESAFE_API_KEY=")
        })
        .ok_or(format!("{path} has no TYPESAFE_API_KEY= line"))?;
    Credentials::bearer(line.trim_matches(|c| c == '"' || c == '\''))
        .map_err(|_| format!("the key in {path} is not a valid bearer token"))
}

fn tls(bundle: &str) -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(bundle).map_err(|e| format!("{bundle}: {e}"))? {
        let _added = roots.add(cert.map_err(|e| format!("{bundle}: {e}"))?);
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// A client that answers every call with the recorded response, opening no socket.
fn recorded() -> Result<JevClient, String> {
    let mut wire = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
        RECORDED.len()
    )
    .into_bytes();
    wire.extend_from_slice(RECORDED);
    let credentials = Credentials::bearer("recorded-run-no-key").map_err(|_| "bearer")?;
    Ok(JevClient::with_target(
        Connector::recorded(Arc::from(wire)),
        typesafe_direct(),
        credentials,
        limits(),
    ))
}

/// The value after `flag`, if `flag` was given.
fn option<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

fn run(args: &[String]) -> Result<String, String> {
    let (mode, jev, tools) = match args.get(1).map(String::as_str) {
        Some("--recorded") => ("recorded", recorded()?, tools::Toolbox::Recorded),
        Some("--live") => {
            let (Some(key_file), Some(bundle), Some(vajra)) =
                (args.get(2), args.get(3), args.get(4))
            else {
                return Err("--live needs KEY_FILE, CA_BUNDLE and VAJRA_MCP".into());
            };
            let jev = JevClient::new(tls(bundle)?, key(key_file)?, limits());
            ("live", jev, tools::Toolbox::Live(vajra.clone()))
        }
        _ => {
            return Err(
                "usage: tracewright --recorded | --live KEY_FILE CA_BUNDLE VAJRA_MCP".into(),
            );
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let review = runtime.block_on(desk::review(jev, tools, limits().max_response_bytes.get()))?;
    let save = |flag: &str, bytes: &[u8]| match option(args, flag) {
        Some(path) => std::fs::write(path, bytes).map_err(|e| format!("{path}: {e}")),
        None => Ok(()),
    };
    save("--save", &review.raw)?;
    save("--save-tools", &review.tools_raw)?;
    save("--transcript", report::transcript(mode, &review).as_bytes())?;
    Ok(report::report(mode, &review))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (text, code) = match run(&args) {
        Ok(text) => (text, ExitCode::SUCCESS),
        Err(reason) => (format!("tracewright: {reason}\n"), ExitCode::FAILURE),
    };
    let _written = io::stdout().lock().write_all(text.as_bytes());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded review names the session cache's config change as the root cause, rules
    /// out the earlier disk alarm, finds the revert, and streams the whole document.
    #[test]
    fn recorded_review() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let review = runtime
            .block_on(desk::review(
                recorded().unwrap(),
                tools::Toolbox::Recorded,
                1 << 25,
            ))
            .unwrap();
        let text = report::report("recorded", &review);
        let root = review
            .root
            .and_then(|n| review.evidence.chains.get(n))
            .unwrap();
        assert_eq!(
            (root.entity.as_str(), root.trigger.as_str()),
            ("session-cache", "config_applied"),
            "{text}"
        );
        let roles: Vec<(&str, &str)> = review
            .evidence
            .chains
            .iter()
            .zip(&review.analysis.chains)
            .map(|(c, v)| (c.entity.as_str(), v.role.as_str()))
            .collect();
        assert_eq!(roles, EXPECTED, "{text}");
        assert!(review.remediation.starts_with("oncall reverted"), "{text}");
        assert_eq!(
            review.states.first().map(String::as_str),
            Some("TASK_STATE_SUBMITTED")
        );
        assert_eq!(
            review.states.last().map(String::as_str),
            Some("TASK_STATE_COMPLETED")
        );
        assert!(review.document.contains("## Remediation"), "{text}");
        assert_eq!(review.raw, RECORDED);
    }

    const EXPECTED: [(&str, &str); 5] = [
        ("search-indexer", "unrelated"),
        ("session-cache", "root_cause"),
        ("orders-db", "propagated"),
        ("checkout-api", "propagated"),
        ("edge", "propagated"),
    ];
}
