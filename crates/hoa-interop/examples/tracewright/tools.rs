//! The tracer's tools: two MCP tool calls to vajra over stdio, `vajra_cascade` on the whole log
//! corpus and `vajra_drift` from the quiet baseline to the incident window.
//!
//! Live, the tracer starts `vajra-mcp`, sends `initialize`, `notifications/initialized` and the
//! two `tools/call` requests, closes its input and reads the replies. Recorded, it reads replies
//! saved from a live run (`--save-tools`). Both go through the same parser.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};

use hoa_core::json::{self, Value};
use hoa_interop::artifact;

use crate::wire::{array, object, quoted, text};

/// vajra's replies from a live run, one JSON-RPC message per line.
const RECORDED: &[u8] = include_bytes!("vajra-results.ndjson");

/// Where the corpus lives, for a live run.
const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/tracewright");

/// The most a tool run may print: far above the ~6 KiB these two calls return.
const MAX_REPLY_BYTES: u64 = 1 << 20;

/// How the tracer reaches vajra.
#[derive(Debug, Clone)]
pub(crate) enum Toolbox {
    /// Start this `vajra-mcp` binary.
    Live(String),
    /// Replay the saved replies.
    Recorded,
}

/// What the two tool calls returned.
#[derive(Debug)]
pub(crate) struct Results {
    /// The server's name and version, from `initialize`.
    pub(crate) server: String,
    pub(crate) cascade: Value,
    pub(crate) drift: Value,
    /// The replies as received, for `--save-tools`.
    pub(crate) raw: Vec<u8>,
}

fn requests() -> String {
    let path = |file: &str| quoted(&format!("{DIR}/{file}"));
    [
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\
         \"capabilities\":{},\"clientInfo\":{\"name\":\"tracewright\",\"version\":\"0\"}}}"
            .to_owned(),
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}".to_owned(),
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{{\"name\":\"vajra_cascade\",\
             \"arguments\":{{\"path\":{},\"entity_field\":\"component\",\"time_field\":\"ts\",\
             \"event_field\":\"event\",\"response_values\":\"error\"}}}}}}",
            path("corpus.ndjson")
        ),
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{{\"name\":\"vajra_drift\",\
             \"arguments\":{{\"baseline\":{},\"candidate\":{},\"format\":\"json\"}}}}}}",
            path("baseline.ndjson"),
            path("incident.ndjson")
        ),
    ]
    .join("\n")
        + "\n"
}

/// Runs `vajra-mcp` once with the four messages and returns what it printed.
#[expect(
    clippy::disallowed_methods,
    reason = "the example is the consumer: it owns this process, and the library starts none"
)]
fn spawn(program: &str) -> Result<Vec<u8>, String> {
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    {
        let mut input = child.stdin.take().ok_or("vajra-mcp has no input")?;
        input
            .write_all(requests().as_bytes())
            .map_err(|e| format!("writing to vajra-mcp: {e}"))?;
    }
    let mut out = Vec::new();
    let stdout = child.stdout.take().ok_or("vajra-mcp has no output")?;
    let _read = stdout
        .take(MAX_REPLY_BYTES)
        .read_to_end(&mut out)
        .map_err(|e| format!("reading vajra-mcp: {e}"))?;
    let status = child.wait().map_err(|e| format!("vajra-mcp: {e}"))?;
    if !status.success() {
        return Err(format!("vajra-mcp exited with {status}"));
    }
    Ok(out)
}

/// The JSON a `tools/call` reply carries in its first text content.
fn tool_json(reply: &Value) -> Result<Value, String> {
    let result = object(reply)
        .and_then(|r| r.get("result"))
        .and_then(object)
        .ok_or("tool reply has no result")?;
    if matches!(result.get("isError"), Some(Value::Bool(true))) {
        return Err("vajra reported a tool error".into());
    }
    let first = array(result, "content")
        .first()
        .and_then(object)
        .and_then(|c| text(c, "text"))
        .ok_or("tool reply has no text content")?;
    json::decode(first.as_bytes(), artifact::limits()).map_err(|e| format!("tool JSON: {e:?}"))
}

fn server_of(reply: &Value) -> String {
    let info = object(reply)
        .and_then(|r| r.get("result"))
        .and_then(object)
        .and_then(|r| r.get("serverInfo"))
        .and_then(object);
    let part = |key: &str| info.and_then(|i| text(i, key)).unwrap_or("?").to_owned();
    format!("{} {}", part("name"), part("version"))
}

/// Parses the replies, matching each to its request by id.
pub(crate) fn parse(raw: Vec<u8>) -> Result<Results, String> {
    let (mut server, mut cascade, mut drift) = (None, None, None);
    for line in raw.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let reply = json::decode(line, artifact::limits()).map_err(|e| format!("{e:?}"))?;
        match object(&reply).and_then(|r| r.get("id")) {
            Some(Value::Number(id)) if id.text() == "1" => server = Some(server_of(&reply)),
            Some(Value::Number(id)) if id.text() == "2" => cascade = Some(tool_json(&reply)?),
            Some(Value::Number(id)) if id.text() == "3" => drift = Some(tool_json(&reply)?),
            _ => {}
        }
    }
    Ok(Results {
        server: server.ok_or("vajra-mcp did not answer initialize")?,
        cascade: cascade.ok_or("vajra_cascade did not answer")?,
        drift: drift.ok_or("vajra_drift did not answer")?,
        raw,
    })
}

impl Toolbox {
    /// Makes the two tool calls.
    pub(crate) fn run(&self) -> Result<Results, String> {
        match self {
            Self::Live(program) => parse(spawn(program)?),
            Self::Recorded => parse(RECORDED.to_vec()),
        }
    }
}
