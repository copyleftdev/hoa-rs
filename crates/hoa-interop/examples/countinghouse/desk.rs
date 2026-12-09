//! One day at the desk: clerk to auditor to Jev, then controller to treasurer.

use core::fmt::Write as _;

use hoa_core::json::{self, Value};
use hoa_interop::artifact::{self, Outcome};
use hoa_interop::service::InferenceServiceAdapter;
use hoa_jev_client::JevClient;
use hoa_jev_types::{RequestOptions, validate_request};
use hoa_transport::http1::Limits;

use crate::agents::{self, Decision, Review, Treasurer};
use crate::books::{self, INBOX, RISK, dollars, quoted};

/// What happened, for the report and the transcript.
#[derive(Debug)]
pub(crate) struct Day {
    pub(crate) requested: String,
    pub(crate) model: String,
    pub(crate) usage: String,
    pub(crate) questions: usize,
    pub(crate) audit_state: String,
    pub(crate) reviews: Vec<Review>,
    pub(crate) treasury_state: String,
    pub(crate) scheduled: Vec<String>,
    pub(crate) total_cents: u64,
    pub(crate) raw: Vec<u8>,
}

/// The clerk's batch through the auditor: Jev's validated response, and the task state.
async fn audit(
    jev: JevClient,
    limits: &Limits,
) -> Result<(hoa_jev_types::Response, String), String> {
    let jev_request = books::request();
    let request = validate_request(&jev_request, RequestOptions::default()).map_err(|r| {
        format!(
            "the clerk's request is invalid: {} at {}",
            r.code.name(),
            r.at
        )
    })?;
    let auditor = InferenceServiceAdapter::new(jev, RequestOptions::default());
    let task = agents::ask(&auditor, &agents::clerk_envelope("batch-1", &jev_request)).await?;
    let (state, made) = agents::first_artifact(&task)?;
    let decoded = artifact::decode(&made).map_err(|e| format!("auditor artifact: {e:?}"))?;
    if let Outcome::Failed(error) = &decoded.outcome {
        let text =
            String::from_utf8_lossy(&json::encode(&Value::Object(error.clone()))).into_owned();
        return Err(format!("the auditor's Jev call failed ({state}): {text}"));
    }
    let response = decoded
        .response(&request, limits.max_response_bytes.get())
        .ok_or("the artifact holds no response")?
        .map_err(|r| format!("Jev's answer was refused: {}", r.refusal.code.name()))?;
    Ok((response, state))
}

/// The controller's approved invoices through the treasurer: task state and scheduled ids.
async fn pay(reviews: &[Review]) -> Result<(String, Vec<String>, u64), String> {
    let approved: Vec<&Review> = reviews
        .iter()
        .filter(|r| r.decision == Decision::Approve)
        .collect();
    let task = agents::ask(&Treasurer, &agents::payment_order(&approved)).await?;
    let (state, made) = agents::first_artifact(&task)?;
    let Value::Object(artifact) = made.document() else {
        return Err("the payment run is not an object".into());
    };
    let data = match artifact.get("parts") {
        Some(Value::Array(parts)) => match parts.first() {
            Some(Value::Object(part)) => part.get("data").cloned(),
            _ => None,
        },
        _ => None,
    };
    let Some(Value::Object(data)) = data else {
        return Err("the payment run has no data".into());
    };
    let scheduled = match data.get("scheduled") {
        Some(Value::Array(ids)) => ids
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let total = match data.get("total_cents") {
        Some(Value::Number(n)) => n.text().parse().unwrap_or(0),
        _ => 0,
    };
    Ok((state, scheduled, total))
}

/// Runs the day with `jev` answering the auditor.
pub(crate) async fn day(jev: JevClient, limits: Limits) -> Result<Day, String> {
    let (response, audit_state) = audit(jev, &limits).await?;
    let reviews = agents::reviews(&response)?;
    let (treasury_state, scheduled, total_cents) = pay(&reviews).await?;
    Ok(Day {
        requested: response.requested().as_str().to_owned(),
        model: response.model().as_str().to_owned(),
        usage: String::from_utf8_lossy(&json::encode(&Value::Object(response.usage().clone())))
            .into_owned(),
        questions: response.answers().count(),
        audit_state,
        reviews,
        treasury_state,
        scheduled,
        total_cents,
        raw: response.raw().to_vec(),
    })
}

/// The day as text for a terminal.
pub(crate) fn report(mode: &str, day: &Day) -> String {
    let mut out = String::new();
    let _w = writeln!(out, "Countinghouse: {} invoices, {mode} run", INBOX.len());
    let _w = writeln!(
        out,
        "clerk -> auditor   A2A SendMessage, {} typed questions in one Jev request ({})",
        day.questions, day.requested
    );
    let _w = writeln!(
        out,
        "auditor <- jev     answered by {}, usage {}; task {}\n",
        day.model, day.usage, day.audit_state
    );
    for r in &day.reviews {
        let _w = writeln!(
            out,
            "{:<9} {:<23} {:>12}  duplicate {:.2}  {:<21} risk: {:<10} -> {}",
            r.invoice.id,
            r.invoice.vendor,
            dollars(r.invoice.cents),
            r.duplicate,
            r.category,
            RISK.get(r.risk)
                .and_then(|t| t.split(':').next())
                .unwrap_or("?"),
            r.decision.name().to_uppercase()
        );
    }
    let _w = writeln!(
        out,
        "\ncontroller -> treasurer   A2A SendMessage; task {}: scheduled {} for {}",
        day.treasury_state,
        day.scheduled.join(", "),
        dollars(day.total_cents)
    );
    out
}

fn review_json(r: &Review) -> String {
    format!(
        "{{\"id\":{},\"vendor\":{},\"cents\":{},\"memo\":{},\"duplicate\":{},\"category\":{},\
         \"category_confidence\":{},\"risk\":{},\"risk_label\":{},\"risk_score\":{},\
         \"risk_confidence\":{},\"decision\":{}}}",
        quoted(r.invoice.id),
        quoted(r.invoice.vendor),
        r.invoice.cents,
        quoted(r.invoice.memo),
        r.duplicate,
        quoted(&r.category),
        r.category_confidence,
        r.risk,
        quoted(RISK.get(r.risk).copied().unwrap_or("")),
        r.risk_score,
        r.risk_confidence,
        quoted(r.decision.name())
    )
}

/// The day as JSON: the site's replay is drawn from this.
pub(crate) fn transcript(mode: &str, day: &Day) -> String {
    let reviews: Vec<String> = day.reviews.iter().map(review_json).collect();
    let scheduled: Vec<String> = day.scheduled.iter().map(|s| quoted(s)).collect();
    format!(
        "{{\"schema\":\"countinghouse/transcript/1\",\"run\":{},\"requested\":{},\"model\":{},\
         \"usage\":{},\"questions\":{},\"audit_task\":{},\"invoices\":[{}],\"treasury_task\":{},\
         \"scheduled\":[{}],\"total_cents\":{}}}\n",
        quoted(mode),
        quoted(&day.requested),
        quoted(&day.model),
        day.usage,
        day.questions,
        quoted(&day.audit_state),
        reviews.join(","),
        quoted(&day.treasury_state),
        scheduled.join(","),
        day.total_cents
    )
}
