//! Strongroom: a bank's loan-funding round by agents, pairing Jev with agent-calc.
//!
//! A made-up bank's commercial lending desk has eight loan applications and room for only some of
//! them. An intake agent hands over the applications. A quant agent prices each loan through
//! agent-calc (<https://github.com/copyleftdev/agent-calc>), an exact calculator: the monthly
//! payment and the loan's value at the bank's cost of funds, to the cent. An analyst asks Jev,
//! in one request, three typed questions about every memo: how likely the borrower is to fall 90
//! days behind, what the main risk is, and whether the memo holds a red flag. A credit committee
//! agent holds red-flagged loans in `INPUT_REQUIRED` until a credit officer answers. The quant
//! turns Jev's probability into expected loss, chooses the book with a binary linear program
//! under the desk's funding, capital and property limits, and checks the choice exactly. A
//! scribe agent streams the minutes back over A2A.
//!
//! The bank, borrowers, memos and people are fictional. Jev reads the memos; agent-calc does
//! every dollar; the desk's rules decide, and people own the decision.
//!
//! ```text
//! cargo run -p hoa-interop --example strongroom -- --recorded
//! cargo run -p hoa-interop --example strongroom -- --live KEY_FILE CA_BUNDLE AGENT_CALC
//! ```
//!
//! `--recorded` replays Jev's response and agent-calc's replies, both recorded from a live run:
//! no key, no network, no agent-calc install, the same round every time. `--live` asks Jev itself
//! and runs `AGENT_CALC` (the `agent-calc` binary) for every calculation; `KEY_FILE` holds a
//! `TYPESAFE_API_KEY=` line and `CA_BUNDLE` the PEM roots to trust. Either mode takes
//! `--transcript PATH` to write the run as JSON; `--live` takes `--save PATH` for Jev's raw
//! response and `--save-calc PATH` for agent-calc's calls.
//!
//! The agents share one process: their A2A requests and replies are JSON-RPC documents handled
//! by `hoa_a2a_server::dispatch`, with no HTTP between them.

mod agents;
mod analyst;
mod book;
mod calc;
mod desk;
mod quant;
mod report;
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

/// The live smoke run's limits: 30 s for every phase, 32 MiB of response.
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
    let (mode, jev, calculator) = match args.get(1).map(String::as_str) {
        Some("--recorded") => ("recorded", recorded()?, calc::Calculator::Recorded),
        Some("--live") => {
            let (Some(key_file), Some(bundle), Some(program)) =
                (args.get(2), args.get(3), args.get(4))
            else {
                return Err("--live needs KEY_FILE, CA_BUNDLE and AGENT_CALC".into());
            };
            let jev = JevClient::new(tls(bundle)?, key(key_file)?, limits());
            ("live", jev, calc::Calculator::Live(program.clone()))
        }
        _ => {
            return Err(
                "usage: strongroom --recorded | --live KEY_FILE CA_BUNDLE AGENT_CALC".into(),
            );
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let round = runtime.block_on(desk::round(
        jev,
        calculator,
        limits().max_response_bytes.get(),
    ))?;
    let save = |flag: &str, bytes: &[u8]| match option(args, flag) {
        Some(path) => std::fs::write(path, bytes).map_err(|e| format!("{path}: {e}")),
        None => Ok(()),
    };
    save("--save", &round.raw)?;
    save("--save-calc", &round.calc_raw)?;
    save("--transcript", report::transcript(mode, &round).as_bytes())?;
    Ok(report::report(mode, &round))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (text, code) = match run(&args) {
        Ok(text) => (text, ExitCode::SUCCESS),
        Err(reason) => (format!("strongroom: {reason}\n"), ExitCode::FAILURE),
    };
    let _written = io::stdout().lock().write_all(text.as_bytes());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded_round() -> desk::Round {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(desk::round(
                recorded().unwrap(),
                calc::Calculator::Recorded,
                1 << 25,
            ))
            .unwrap()
    }

    /// Every application in the fixture parses and stays in range.
    #[test]
    fn applications_parse() {
        assert_eq!(book::all().len(), 8);
    }

    /// The recorded round holds the one loan with undisclosed related-party sales, funds the two
    /// loans worth more than their expected loss, stays inside every limit, and streams the whole
    /// minutes.
    #[test]
    fn recorded_round_decides() {
        let round = recorded_round();
        let text = report::report("recorded", &round);
        let decisions: Vec<(&str, bool, bool)> = round
            .priced
            .iter()
            .zip(&round.verdicts)
            .zip(&round.outcomes)
            .map(|((p, v), o)| (p.loan.id.as_str(), desk::held(v), o.fund))
            .collect();
        assert_eq!(decisions, EXPECTED, "{text}");
        assert!(round.room.iter().all(|r| !r.starts_with('-')), "{text}");
        assert_eq!(round.book_value, "370931.40", "{text}");
        assert_eq!(round.calls, 29, "{text}");
        assert_eq!(round.outcomes.get(6).map(|o| o.hold.len()), Some(2));
        assert_eq!(
            round.states.first().map(String::as_str),
            Some("TASK_STATE_SUBMITTED")
        );
        assert_eq!(
            round.states.last().map(String::as_str),
            Some("TASK_STATE_COMPLETED")
        );
        assert!(
            round.document.contains("## Held for a credit officer"),
            "{text}"
        );
        assert_eq!(round.raw, RECORDED);
    }

    /// Each loan: held for a credit officer, funded.
    const EXPECTED: [(&str, bool, bool); 8] = [
        ("L1", false, true),
        ("L2", false, false),
        ("L3", false, false),
        ("L4", false, false),
        ("L5", false, false),
        ("L6", false, false),
        ("L7", true, false),
        ("L8", false, true),
    ];

    /// A recorded calculation whose request no longer matches is refused, not replayed.
    #[test]
    fn changed_request_is_refused() {
        let calls = calc::Calls::new(calc::Calculator::Recorded);
        let loans = book::all();
        let first = loans.first().unwrap();
        let mut changed = first.clone();
        changed.rate_bp += 1;
        assert!(calls.amount("payment-L1", &calc::payment(first)).is_ok());
        let refused = calls
            .amount("payment-L1", &calc::payment(&changed))
            .unwrap_err();
        assert!(
            refused.contains("differs from the recorded one"),
            "{refused}"
        );
    }

    /// A probability becomes an exact rational, and nothing else does.
    #[test]
    fn probabilities_are_exact() {
        assert_eq!(
            calc::probability(0.125).unwrap(),
            "{\"kind\":\"rational\",\"numerator\":\"125\",\"denominator\":\"1000\"}"
        );
        assert!(calc::probability(1.5).is_err());
        assert!(calc::probability(-0.1).is_err());
    }

    /// Money reads as money.
    #[test]
    fn money_is_grouped() {
        assert_eq!(book::money("-8064.54"), "-$8,064.54");
        assert_eq!(book::money("370931.40"), "$370,931.40");
        assert_eq!(book::dollars(22_000_000), "$22,000,000");
    }
}
