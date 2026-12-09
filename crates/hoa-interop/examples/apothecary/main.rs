//! Apothecary: a pharmacy network across three regions, built on Jev and A2A with HOA.
//!
//! Each regional pharmacy is an A2A agent with a signed Agent Card. The router verifies every
//! card, refuses an impostor, and asks a triage agent about the day's prescriptions: one Jev
//! request with four typed questions per order (is it complete, how must it be handled, how
//! urgent, and is there an interaction or dosing concern for a pharmacist). It routes each order
//! by the network's rules: controlled medicines only where licensed, cold chain only where there
//! is capacity, and patient records that never leave a region that keeps them. An order Jev flags
//! waits in `INPUT_REQUIRED` until a pharmacist answers on the same task; then it is rejected, or
//! released and filled. Every fill streams its steps, checked with `EventFeed` and `StreamCheck`.
//!
//! The patients, regions, rules and clinical notes are made up, and nothing here is medical
//! advice. Jev only raises flags; the pharmacist decides, and here the pharmacist's decisions
//! are written down so the run repeats.
//!
//! ```text
//! cargo run -p hoa-interop --example apothecary -- --recorded
//! cargo run -p hoa-interop --example apothecary -- --live KEY_FILE CA_BUNDLE
//! ```
//!
//! `--recorded` replays a Jev response recorded from a live run: no key, no network, the same
//! result every time. `--live` asks Jev itself; `KEY_FILE` holds a `TYPESAFE_API_KEY=` line and
//! `CA_BUNDLE` the PEM roots to trust. Either mode takes `--transcript PATH` to write the run as
//! JSON, and `--live` takes `--save PATH` to keep Jev's raw response for a later replay.
//!
//! The agents share one process: their A2A requests and replies are JSON-RPC documents handled
//! by `hoa_a2a_server::dispatch`, with no HTTP between them.

mod cards;
mod formulary;
mod network;
mod pharmacy;
mod router;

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

/// Jev's answer to `formulary::request()`, recorded from a live run with `--live … --save`.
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
    let (mode, jev) = match args.get(1).map(String::as_str) {
        Some("--recorded") => ("recorded", recorded()?),
        Some("--live") => {
            let (Some(key_file), Some(bundle)) = (args.get(2), args.get(3)) else {
                return Err("--live needs KEY_FILE and CA_BUNDLE".into());
            };
            (
                "live",
                JevClient::new(tls(bundle)?, key(key_file)?, limits()),
            )
        }
        _ => return Err("usage: apothecary --recorded | --live KEY_FILE CA_BUNDLE".into()),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let day = runtime.block_on(network::day(jev, limits().max_response_bytes.get()))?;
    if let Some(path) = option(args, "--save") {
        std::fs::write(path, &day.raw).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = option(args, "--transcript") {
        std::fs::write(path, network::transcript(mode, &day))
            .map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(network::report(mode, &day))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (text, code) = match run(&args) {
        Ok(text) => (text, ExitCode::SUCCESS),
        Err(reason) => (format!("apothecary: {reason}\n"), ExitCode::FAILURE),
    };
    let _written = io::stdout().lock().write_all(text.as_bytes());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded day ends every order the same way each time, and refuses the impostor card.
    #[test]
    fn recorded_day() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let day = runtime
            .block_on(network::day(recorded().unwrap(), 1 << 25))
            .unwrap();
        let results: Vec<&str> = day.orders.iter().map(|o| o.result.as_str()).collect();
        assert_eq!(results, EXPECTED, "{}", network::report("recorded", &day));
        assert_eq!(day.cards.iter().filter(|c| !c.trusted).count(), 1);
        assert_eq!(day.raw, RECORDED);
    }

    const EXPECTED: [&str; 6] = [
        "Filled by Northgate",
        "Westmark has no cold-chain capacity today, and its patient records stay in the region: held there",
        "Not dispensed: pharmacist decision",
        "Incomplete prescription: returned to the prescriber",
        "Filled by Northgate",
        "Filled after pharmacist review",
    ];
}
