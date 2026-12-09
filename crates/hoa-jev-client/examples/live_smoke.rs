//! The live Jev smoke run (RFC-0022, HOA-056), driven by `tools/live_smoke.py`.
//!
//! `live_smoke KEY_FILE CA_BUNDLE TOTAL_MS MAX_RESPONSE_BYTES` sends one Noul question to
//! TypeSafe's direct route with the selector `jev-latest` and writes one JSON line:
//! `{"status":"ok","selector":…,"model":…,"usage":{…}}`, or `{"status":"failed","reason":…}`
//! with exit status 1. A run that cannot complete (no key, no CA bundle, no network, no credits)
//! is a failure; there is no skip.
//!
//! It reads exactly one variable, `TYPESAFE_API_KEY`, from exactly the named file, never prints
//! it, and records only the status, the returned model and usage.

use core::num::{NonZeroU64, NonZeroUsize};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use hoa_core::json::Value;
use hoa_jev_client::JevClient;
use hoa_jev_types::RequestOptions;
use hoa_transport::credentials::Credentials;
use hoa_transport::http1::Limits;
use hoa_transport::timeout::Timeouts;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

const REQUEST: &[u8] = br#"{"model":"jev-latest","state":"HOA live smoke run: a fixed test message.","questions":{"is_test":{"type":"noul","instructions":"Is this message a test?"}}}"#;

fn key(path: &str) -> Option<Credentials> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().map(str::trim).find_map(|l| {
        l.strip_prefix("export ")
            .unwrap_or(l)
            .strip_prefix("TYPESAFE_API_KEY=")
    })?;
    Credentials::bearer(line.trim_matches(|c| c == '"' || c == '\'')).ok()
}

fn tls(bundle: &str) -> Option<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(bundle).ok()? {
        let _added = roots.add(cert.ok()?);
    }
    if roots.is_empty() {
        return None;
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(Arc::new(config))
}

fn escape(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            '"' | '\\' => vec!['\\', c],
            c if c.is_control() => format!("\\u{:04x}", u32::from(c)).chars().collect(),
            c => vec![c],
        })
        .collect()
}

fn usage(usage: &hoa_core::json::Object) -> String {
    let fields: Vec<String> = usage
        .iter()
        .map(|(k, v)| match v {
            Value::Number(n) => format!("\"{}\":{}", escape(k), n.text()),
            _ => format!("\"{}\":null", escape(k)),
        })
        .collect();
    format!("{{{}}}", fields.join(","))
}

fn limits(total_ms: u64, max_bytes: usize) -> Option<Limits> {
    // Only the total bounds the smoke; each phase limit equals it (numbers.md).
    let total = NonZeroU64::new(total_ms)?;
    let timeouts = Timeouts {
        connect: total,
        tls: total,
        response_header: total,
        total,
        stream_idle: total,
    };
    Some(Limits {
        timeouts,
        max_response_bytes: NonZeroUsize::new(max_bytes)?,
    })
}

fn run(args: &[String]) -> Result<String, String> {
    let [_, key_file, bundle, total, max] = args else {
        return Err("usage".into());
    };
    let credentials = key(key_file).ok_or("no-key")?;
    let config = tls(bundle).ok_or("no-ca-bundle")?;
    let limits = limits(
        total.parse().map_err(|_| "bad-total")?,
        max.parse().map_err(|_| "bad-max")?,
    )
    .ok_or("bad-limits")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "no-runtime")?;
    let client = JevClient::new(config, credentials, limits);
    let response = runtime
        .block_on(client.infer(REQUEST, RequestOptions::default()))
        .map_err(|e| {
            let status = e.status.map_or_else(|| "null".into(), |s| s.to_string());
            format!(
                "{}\",\"certainty\":\"{}\",\"http_status\":{status},\"kind\":\"{}",
                e.kind.name(),
                e.certainty,
                e.kind.name()
            )
        })?;
    Ok(format!(
        "{{\"status\":\"ok\",\"selector\":\"{}\",\"model\":\"{}\",\"usage\":{}}}",
        escape(response.requested().as_str()),
        escape(response.model().as_str()),
        usage(response.usage())
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (line, code) = match run(&args) {
        Ok(line) => (line, ExitCode::SUCCESS),
        Err(reason) => (
            format!("{{\"status\":\"failed\",\"reason\":\"{reason}\"}}"),
            ExitCode::FAILURE,
        ),
    };
    let mut out = io::stdout().lock();
    let _written = writeln!(out, "{line}");
    code
}
