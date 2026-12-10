//! The lending desk: collects the applications, has the quant price them, asks Jev about every
//! memo through the analyst, holds red-flagged loans with the committee, has the quant pick the
//! book, and has the scribe write the minutes.

use std::sync::Mutex;

use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{Object, Value};
use hoa_interop::artifact::{self, Outcome};
use hoa_interop::envelope::REQUEST_SCHEMA;
use hoa_interop::service::InferenceServiceAdapter;
use hoa_jev_client::JevClient;
use hoa_jev_types::{RequestOptions, Response, validate_request};

use crate::agents::{Committee, Intake, Quant, Scribe};
use crate::analyst::{self, Priced, Verdict};
use crate::book::{self, Loan, ROUND};
use crate::calc::{Calculator, Calls};
use crate::wire::{array, encoded, object, quoted, rpc, send, state_of, stream, text};

/// The made-up credit officer who answers the committee's holds.
pub(crate) const OFFICER: &str = "M. Achterberg, credit officer";

/// What the officer says on every hold in this run.
pub(crate) const OFFICER_NOTE: &str =
    "Not funded this round: returned to the relationship manager to clear the red flag";

/// How the round ended for one loan.
#[derive(Debug, Clone)]
pub(crate) struct Fate {
    pub(crate) risk_adjusted: String,
    pub(crate) fund: bool,
    /// The committee task's states, if the loan was held.
    pub(crate) hold: Vec<String>,
}

/// The finished round.
#[derive(Debug)]
pub(crate) struct Round {
    pub(crate) priced: Vec<Priced>,
    pub(crate) verdicts: Vec<Verdict>,
    pub(crate) outcomes: Vec<Fate>,
    /// Room left under funding, capital and property, to the cent.
    pub(crate) room: [String; 3],
    pub(crate) book_value: String,
    /// The intake task's final state.
    pub(crate) intake: String,
    pub(crate) calls: usize,
    pub(crate) states: Vec<String>,
    pub(crate) document: String,
    pub(crate) requested: String,
    pub(crate) model: String,
    pub(crate) usage: String,
    pub(crate) raw: Vec<u8>,
    pub(crate) calc_raw: Vec<u8>,
}

fn artifact_data(task: &Object) -> Result<&Object, String> {
    let first = array(task, "artifacts")
        .first()
        .and_then(object)
        .ok_or("the task has no artifact")?;
    array(first, "parts")
        .first()
        .and_then(object)
        .and_then(|p| p.get("data"))
        .and_then(object)
        .ok_or("the artifact has no data".into())
}

/// The analyst's Jev call, through the A2A inference adapter.
async fn analyse(jev: JevClient, priced: &[Priced], max_bytes: usize) -> Result<Response, String> {
    let raw = analyst::request(priced);
    let request = validate_request(&raw, RequestOptions::default())
        .map_err(|r| format!("analyst request invalid: {} at {}", r.code.name(), r.at))?;
    let agent = InferenceServiceAdapter::new(jev, RequestOptions::default());
    let data = format!(
        "{{\"schema\":{},\"request_id\":\"credit-1\",\"payload\":{}}}",
        quoted(REQUEST_SCHEMA),
        String::from_utf8_lossy(&raw)
    );
    let task = send(&agent, &rpc("SendMessage", "desk-credit-1", &data)).await?;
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

/// The desk's rule: a loan is held for a credit officer when Jev says a red flag is more likely
/// than not.
pub(crate) fn held(verdict: &Verdict) -> bool {
    verdict.flag > 0.5
}

/// Sends the quant one phase and returns its artifact data, or the quant's own reason.
async fn ask_quant(quant: &Quant, phase: &str, rest: &str) -> Result<Object, String> {
    let data = format!("{{\"phase\":\"{phase}\",{rest}}}");
    let answer = send(
        quant,
        &rpc("SendMessage", &format!("desk-{phase}-1"), &data),
    )
    .await;
    let task = answer.map_err(|e| {
        let kept = quant.failure.lock().ok().and_then(|mut f| f.take());
        kept.unwrap_or(e)
    })?;
    artifact_data(&task).cloned()
}

fn priced(loans: &[Loan], data: &Object) -> Result<Vec<Priced>, String> {
    let items = array(data, "priced");
    loans
        .iter()
        .map(|loan| {
            let p = items
                .iter()
                .filter_map(object)
                .find(|p| text(p, "id") == Some(loan.id.as_str()))
                .ok_or(format!("the quant did not price {}", loan.id))?;
            let field = |k: &str| {
                text(p, k)
                    .map(str::to_owned)
                    .ok_or(format!("{}: no {k}", loan.id))
            };
            Ok(Priced {
                loan: loan.clone(),
                payment: field("payment")?,
                value: field("value")?,
            })
        })
        .collect()
}

/// Holds each red-flagged loan with the committee, and records the officer's answer.
async fn holds(verdicts: &[Verdict], loans: &[Loan]) -> Result<Vec<Vec<String>>, String> {
    let committee = Committee::default();
    let mut out = Vec::new();
    for (loan, verdict) in loans.iter().zip(verdicts) {
        if !held(verdict) {
            out.push(Vec::new());
            continue;
        }
        let note = format!("Held: red flag {:.2}; needs a credit officer", verdict.flag);
        let data = format!(
            "{{\"loan\":{},\"note\":{}}}",
            quoted(&loan.id),
            quoted(&note)
        );
        let task = send(
            &committee,
            &rpc("SendMessage", &format!("hold-{}", loan.id), &data),
        )
        .await?;
        let id = text(&task, "id")
            .ok_or("the hold has no task id")?
            .to_owned();
        let answer = format!("{{\"fund\":false,\"note\":{}}}", quoted(OFFICER_NOTE));
        let body = crate::wire::rpc_on(&id, &format!("officer-{}", loan.id), &answer);
        let after = send(&committee, &body).await?;
        out.push(vec![state_of(&task), state_of(&after)]);
    }
    Ok(out)
}

fn verdicts_json(loans: &[Loan], verdicts: &[Verdict]) -> String {
    let items: Vec<String> = loans
        .iter()
        .zip(verdicts)
        .map(|(l, v)| {
            format!(
                "{{\"id\":{},\"default\":{},\"hold\":{}}}",
                quoted(&l.id),
                v.default,
                held(v)
            )
        })
        .collect();
    format!("\"verdicts\":[{}]", items.join(","))
}

fn outcomes(loans: &[Loan], data: &Object, holds: Vec<Vec<String>>) -> Result<Vec<Fate>, String> {
    let items = array(data, "loans");
    loans
        .iter()
        .zip(holds)
        .map(|(loan, hold)| {
            let o = items
                .iter()
                .filter_map(object)
                .find(|o| text(o, "id") == Some(loan.id.as_str()))
                .ok_or(format!("the allocation leaves out {}", loan.id))?;
            Ok(Fate {
                risk_adjusted: text(o, "risk_adjusted")
                    .ok_or("no risk-adjusted value")?
                    .to_owned(),
                fund: matches!(o.get("fund"), Some(Value::Bool(true))),
                hold,
            })
        })
        .collect()
}

/// Runs the round with `jev` answering the analyst and `calculator` doing the money.
pub(crate) async fn round(
    jev: JevClient,
    calculator: Calculator,
    max_bytes: usize,
) -> Result<Round, String> {
    let intake = send(
        &Intake,
        &rpc(
            "SendMessage",
            "desk-intake-1",
            &format!("{{\"round\":{}}}", quoted(ROUND)),
        ),
    )
    .await?;
    let collected = artifact_data(&intake)?;
    let loans = book::from_artifact(collected)?;
    let applications = format!(
        "\"applications\":{}",
        encoded(collected.get("applications").ok_or("no applications")?)
    );
    let quant = Quant {
        calls: Calls::new(calculator),
        failure: Mutex::new(None),
    };
    let pricing = ask_quant(&quant, "price", &applications).await?;
    let priced = priced(&loans, &pricing)?;
    let response = analyse(jev, &priced, max_bytes).await?;
    let verdicts = analyst::verdicts(&response, loans.len())?;
    let holds = holds(&verdicts, &loans).await?;
    let rest = format!("{applications},{}", verdicts_json(&loans, &verdicts));
    let allocation = ask_quant(&quant, "allocate", &rest).await?;
    let room = allocation.get("room").and_then(object).ok_or("no room")?;
    let left = |k: &str| {
        text(room, k)
            .map(str::to_owned)
            .ok_or(format!("no {k} room"))
    };
    let mut round = Round {
        outcomes: outcomes(&loans, &allocation, holds)?,
        room: [left("funding")?, left("capital")?, left("property")?],
        book_value: text(&allocation, "book_value")
            .ok_or("no book value")?
            .to_owned(),
        intake: state_of(&intake),
        calls: quant.calls.count(),
        states: Vec::new(),
        document: String::new(),
        requested: response.requested().as_str().to_owned(),
        model: response.model().as_str().to_owned(),
        usage: encoded(&Value::Object(response.usage().clone())),
        raw: response.raw().to_vec(),
        calc_raw: quant.calls.raw(),
        priced,
        verdicts,
    };
    write(&mut round).await?;
    Ok(round)
}

/// Has the scribe stream the minutes, and assembles the document from its chunks.
async fn write(round: &mut Round) -> Result<(), String> {
    let sections: Vec<String> = crate::report::sections(round)
        .iter()
        .map(|(h, b)| format!("{{\"heading\":{},\"body\":{}}}", quoted(h), quoted(b)))
        .collect();
    let data = format!(
        "{{\"round\":{},\"sections\":[{}]}}",
        quoted(ROUND),
        sections.join(",")
    );
    let events = stream(
        &Scribe,
        &rpc("SendStreamingMessage", "desk-minutes-1", &data),
    )
    .await?;
    for event in &events {
        if let Some(update) = event.get("artifactUpdate").and_then(object) {
            if !matches!(update.get("append"), Some(Value::Bool(true))) {
                round.document.clear();
            }
            let artifact = update
                .get("artifact")
                .and_then(object)
                .ok_or("chunk without artifact")?;
            for part in array(artifact, "parts").iter().filter_map(object) {
                round.document.push_str(text(part, "text").unwrap_or(""));
            }
            round.states.push("ARTIFACT".into());
        } else if let Some(update) = event.get("statusUpdate").and_then(object) {
            round.states.push(state_of(update));
        } else if let Some(task) = event.get("task").and_then(object) {
            round.states.push(state_of(task));
        }
    }
    round
        .document
        .push_str("_Written by the scribe agent over A2A._\n");
    Ok(())
}
