//! What vajra found, read back from the tracer's artifact: the cascade chains (one candidate
//! cause per component), the drift from baseline to incident, and the change records.

use hoa_core::json::{Object, Value};

use crate::wire::{array, object, quoted, text};

/// The log corpus: a made-up outage, one JSON record per line.
pub(crate) const CORPUS: &str = include_str!("corpus.ndjson");

/// How the services depend on one another. The tracer knows the map; vajra does not need it.
pub(crate) const DEPENDENCIES: &str = "edge -> checkout-api; checkout-api -> session-cache and \
     orders-db; session-cache misses fall through to orders-db. search-indexer runs a batch job and \
     nothing on the request path depends on it. deployer pushes configuration; cert-manager renews \
     certificates.";

/// One chain vajra found: on `entity`, `trigger` was followed directly by the failure `response`.
#[derive(Debug, Clone)]
pub(crate) struct Chain {
    pub(crate) entity: String,
    pub(crate) trigger: String,
    pub(crate) trigger_time: String,
    pub(crate) response: String,
    pub(crate) response_time: String,
}

/// One drifted field and its unit-free effect size.
#[derive(Debug, Clone)]
pub(crate) struct Shift {
    pub(crate) path: String,
    pub(crate) effect: f64,
}

/// Everything the tracer hands on.
#[derive(Debug, Clone)]
pub(crate) struct Evidence {
    pub(crate) server: String,
    pub(crate) chains: Vec<Chain>,
    pub(crate) events: usize,
    pub(crate) added: Vec<String>,
    pub(crate) shifts: Vec<Shift>,
    pub(crate) severity: String,
    /// Each record in the corpus that carries a `change`, as JSON text.
    pub(crate) changes: Vec<String>,
}

/// The corpus records that carry a `change` field: the tracer's own filter, no tool needed.
pub(crate) fn change_records() -> Vec<&'static str> {
    CORPUS
        .lines()
        .filter(|l| l.contains("\"change\":"))
        .take(64)
        .collect()
}

fn number(o: &Object, key: &str) -> f64 {
    match o.get(key) {
        Some(Value::Number(n)) => n.value(),
        _ => 0.0,
    }
}

fn chain(value: &Value) -> Option<Chain> {
    let c = object(value)?;
    let side = |key: &str| c.get(key).and_then(object);
    let (t, r) = (side("trigger")?, side("response")?);
    Some(Chain {
        entity: text(c, "entity")?.to_owned(),
        trigger: text(t, "value")?.to_owned(),
        trigger_time: text(t, "time")?.to_owned(),
        response: text(r, "value")?.to_owned(),
        response_time: text(r, "time")?.to_owned(),
    })
}

/// Reads the tracer's artifact data back into evidence.
pub(crate) fn from_artifact(data: &Object) -> Result<Evidence, String> {
    let cascade = data
        .get("cascade")
        .and_then(object)
        .ok_or("no cascade result")?;
    let drift = data
        .get("drift")
        .and_then(object)
        .ok_or("no drift result")?;
    let mut chains: Vec<Chain> = array(cascade, "cascades")
        .iter()
        .filter_map(chain)
        .collect();
    chains.sort_by(|a, b| a.trigger_time.cmp(&b.trigger_time));
    let mut shifts: Vec<Shift> = array(drift, "distributional_drifts")
        .iter()
        .filter_map(|d| {
            let d = object(d)?;
            Some(Shift {
                path: text(d, "path")?.to_owned(),
                effect: number(d, "effect_size"),
            })
        })
        .collect();
    // The windows are split by time, so the time field drifts by construction: not evidence.
    shifts.retain(|s| s.path != "$[*].ts");
    shifts.sort_by(|a, b| b.effect.total_cmp(&a.effect));
    let strings = |items: &[Value]| -> Vec<String> {
        items
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect()
    };
    let changes = array(data, "changes")
        .iter()
        .map(crate::wire::encoded)
        .collect();
    Ok(Evidence {
        server: text(data, "server").unwrap_or("?").to_owned(),
        events: match cascade.get("total_events") {
            Some(Value::Number(n)) => n.text().parse().unwrap_or(0),
            _ => 0,
        },
        chains,
        added: strings(array(drift, "added_paths")),
        shifts,
        severity: text(drift, "severity").unwrap_or("?").to_owned(),
        changes,
    })
}

impl Evidence {
    /// The evidence as the analyst's Jev state: plain text, every line from vajra or the corpus.
    pub(crate) fn state(&self) -> String {
        let mut out = format!(
            "Incident review for a made-up online shop, 2026-12-09 14:00-14:20 UTC. Customers saw \
             checkout failures. Service map: {DEPENDENCIES}\n\nvajra_cascade over {} log events found \
             these chains (on one component, a last event followed directly by its first failure):\n",
            self.events
        );
        for (n, c) in self.chains.iter().enumerate() {
            out.push_str(&format!(
                "C{n}: {} - {} at {}, then {} at {}\n",
                c.entity, c.trigger, c.trigger_time, c.response, c.response_time
            ));
        }
        out.push_str(&format!(
            "\nvajra_drift from the quiet window (14:00-14:05) to the incident window (14:05-14:15): \
             severity {}; fields that appear only in the incident window: {}; largest shifts: ",
            self.severity,
            self.added.join(", ")
        ));
        let shifts: Vec<String> = self
            .shifts
            .iter()
            .take(4)
            .map(|s| format!("{} {:.2}", s.path, s.effect))
            .collect();
        out.push_str(&shifts.join(", "));
        out.push_str("\n\nRecords with a change field:\n");
        out.push_str(&self.changes.join("\n"));
        out
    }
}

/// The tracer's artifact data: vajra's two results as it returned them, and the change records.
pub(crate) fn artifact_data(server: &str, cascade: &Value, drift: &Value) -> String {
    format!(
        "{{\"server\":{},\"cascade\":{},\"drift\":{},\"changes\":[{}]}}",
        quoted(server),
        crate::wire::encoded(cascade),
        crate::wire::encoded(drift),
        change_records().join(",")
    )
}
