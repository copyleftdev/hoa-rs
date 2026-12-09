//! The incident desk: asks the tracer for vajra's findings, asks Jev about them through the
//! analyst, applies its own rules to name a root cause, and has the scribe write the review.

use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Object, Value};
use hoa_interop::artifact::{self, Outcome};
use hoa_interop::envelope::REQUEST_SCHEMA;
use hoa_interop::service::InferenceServiceAdapter;
use hoa_jev_client::JevClient;
use hoa_jev_types::{RequestOptions, Response, validate_request};

use crate::agents::{Scribe, Tracer};
use crate::analyst::{self, Analysis, SEVERITY};
use crate::evidence::{self, Evidence};
use crate::tools::Toolbox;
use crate::wire::{array, encoded, object, quoted, rpc, send, state_of, stream, text};

/// The made-up incident's id.
pub(crate) const INCIDENT: &str = "INC-1209";

/// The finished review.
#[derive(Debug)]
pub(crate) struct Review {
    pub(crate) evidence: Evidence,
    pub(crate) analysis: Analysis,
    /// The chain the desk named as the root cause, if exactly one qualified.
    pub(crate) root: Option<usize>,
    pub(crate) remediation: String,
    pub(crate) trace_state: String,
    pub(crate) states: Vec<String>,
    pub(crate) document: String,
    pub(crate) requested: String,
    pub(crate) model: String,
    pub(crate) usage: String,
    pub(crate) raw: Vec<u8>,
    pub(crate) tools_raw: Vec<u8>,
}

fn first_artifact_data(task: &Object) -> Option<&Object> {
    let first = array(task, "artifacts").first().and_then(object)?;
    array(first, "parts")
        .first()
        .and_then(object)?
        .get("data")
        .and_then(object)
}

/// The analyst's Jev call, through the A2A inference adapter.
async fn analyse(
    jev: JevClient,
    evidence: &Evidence,
    max_bytes: usize,
) -> Result<Response, String> {
    let raw = analyst::request(evidence);
    let request = validate_request(&raw, RequestOptions::default())
        .map_err(|r| format!("analyst request invalid: {} at {}", r.code.name(), r.at))?;
    let agent = InferenceServiceAdapter::new(jev, RequestOptions::default());
    let data = format!(
        "{{\"schema\":{},\"request_id\":\"analysis-1\",\"payload\":{}}}",
        quoted(REQUEST_SCHEMA),
        String::from_utf8_lossy(&raw)
    );
    let task = send(&agent, &rpc("SendMessage", "desk-analysis-1", &data)).await?;
    let first = array(&task, "artifacts")
        .first()
        .ok_or("the analysis has no artifact")?;
    let made = A2aObject::from_value("Artifact", first.clone()).map_err(|e| format!("{e:?}"))?;
    let decoded = artifact::decode(&made).map_err(|e| format!("{e:?}"))?;
    if let Outcome::Failed(error) = &decoded.outcome {
        return Err(format!(
            "the analyst's Jev call failed: {}",
            encoded(&Value::Object(error.clone()))
        ));
    }
    decoded
        .response(&request, max_bytes)
        .ok_or("the analysis artifact holds no response")?
        .map_err(|r| format!("Jev's answer was refused: {}", r.refusal.code.name()))
}

/// The desk's rule: the root cause is the one chain Jev calls a root cause and says more likely
/// than not started the failures. None or several qualifying means a person must decide.
pub(crate) fn root_of(analysis: &Analysis) -> Option<usize> {
    let mut qualified = analysis
        .chains
        .iter()
        .enumerate()
        .filter(|(_, v)| v.role == "root_cause" && v.root > 0.5)
        .map(|(n, _)| n);
    let first = qualified.next()?;
    qualified.next().is_none().then_some(first)
}

/// A revert of the root component's configuration in the corpus, if there was one.
fn remediation(evidence: &Evidence, root: Option<usize>) -> String {
    let Some(entity) = root
        .and_then(|n| evidence.chains.get(n))
        .map(|c| c.entity.as_str())
    else {
        return "None recorded: no single root cause, so the on-call lead decides".into();
    };
    for record in &evidence.changes {
        let Ok(Value::Object(r)) = json::decode(record.as_bytes(), artifact::limits()) else {
            continue;
        };
        if text(&r, "event") == Some("config_revert") && text(&r, "target") == Some(entity) {
            return format!(
                "{} reverted `{}` on {entity} at {}",
                text(&r, "actor").unwrap_or("someone"),
                text(&r, "change").unwrap_or("the change"),
                text(&r, "ts").unwrap_or("?")
            );
        }
    }
    format!("No revert of {entity} in the logs: open a follow-up")
}

/// Runs the review with `jev` answering the analyst and `tools` reaching vajra.
pub(crate) async fn review(
    jev: JevClient,
    tools: Toolbox,
    max_bytes: usize,
) -> Result<Review, String> {
    let tracer = Tracer {
        tools,
        replies: std::sync::Mutex::new(Vec::new()),
    };
    let ask = format!("{{\"incident\":{}}}", quoted(INCIDENT));
    let traced = send(&tracer, &rpc("SendMessage", "desk-trace-1", &ask)).await?;
    let data = first_artifact_data(&traced).ok_or("the tracer's task has no findings")?;
    let evidence = evidence::from_artifact(data)?;
    let tools_raw = tracer
        .replies
        .lock()
        .map_err(|_| "tracer state poisoned")?
        .clone();
    let response = analyse(jev, &evidence, max_bytes).await?;
    let analysis = analyst::analysis(&response, evidence.chains.len())?;
    let root = root_of(&analysis);
    let remediation = remediation(&evidence, root);
    let mut review = Review {
        trace_state: state_of(&traced),
        root,
        remediation,
        states: Vec::new(),
        document: String::new(),
        requested: response.requested().as_str().to_owned(),
        model: response.model().as_str().to_owned(),
        usage: encoded(&Value::Object(response.usage().clone())),
        raw: response.raw().to_vec(),
        tools_raw,
        evidence,
        analysis,
    };
    write(&mut review).await?;
    Ok(review)
}

/// Has the scribe stream the review, and assembles the document from its chunks.
async fn write(review: &mut Review) -> Result<(), String> {
    let sections: Vec<String> = crate::report::sections(review)
        .iter()
        .map(|(h, b)| format!("{{\"heading\":{},\"body\":{}}}", quoted(h), quoted(b)))
        .collect();
    let data = format!(
        "{{\"incident\":{},\"sections\":[{}]}}",
        quoted(INCIDENT),
        sections.join(",")
    );
    let events = stream(
        &Scribe,
        &rpc("SendStreamingMessage", "desk-review-1", &data),
    )
    .await?;
    for event in &events {
        if let Some(update) = event.get("artifactUpdate").and_then(object) {
            let append = matches!(update.get("append"), Some(Value::Bool(true)));
            if !append {
                review.document.clear();
            }
            let artifact = update
                .get("artifact")
                .and_then(object)
                .ok_or("chunk without artifact")?;
            for part in array(artifact, "parts").iter().filter_map(object) {
                review.document.push_str(text(part, "text").unwrap_or(""));
            }
            review.states.push("ARTIFACT".into());
        } else if let Some(update) = event.get("statusUpdate").and_then(object) {
            review.states.push(state_of(update));
        } else if let Some(task) = event.get("task").and_then(object) {
            review.states.push(state_of(task));
        }
    }
    review
        .document
        .push_str("_Written by the scribe agent over A2A._\n");
    Ok(())
}

/// The likeliest severity's label.
pub(crate) fn severity(analysis: &Analysis) -> &'static str {
    SEVERITY.get(analysis.severity).copied().unwrap_or("?")
}
