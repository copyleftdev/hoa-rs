//! The desk's agents. The clerk and the controller are plain code; the auditor and the treasurer
//! are A2A agents, reached with A2A JSON-RPC through `hoa_a2a_server::dispatch`.

use core::future::Future;

use hoa_a2a_server::{Answer, Capabilities, Handler, dispatch};
use hoa_a2a_types::operations::{ErrorCode, Operation};
use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{self, Object, Value};
use hoa_interop::artifact;
use hoa_interop::envelope::REQUEST_SCHEMA;
use hoa_jev_types::{Answer as Typed, Response};

use crate::books::{CATEGORIES, INBOX, Invoice, RISK, quoted};

/// The A2A features every agent here offers: plain request and answer.
pub(crate) const CAPS: Capabilities = Capabilities {
    streaming: false,
    push_notifications: false,
    extended_agent_card: false,
};

/// The JSON-RPC `SendMessage` request that carries `data` as the message's one data part.
pub(crate) fn send_message(id: u32, message_id: &str, data: &str) -> Vec<u8> {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"SendMessage\",\"params\":{{\"message\":\
         {{\"messageId\":{},\"role\":\"ROLE_USER\",\"parts\":[{{\"data\":{data},\
         \"mediaType\":\"application/json\"}}]}}}}}}",
        quoted(message_id)
    )
    .into_bytes()
}

/// The clerk's message to the auditor: the Jev request inside a HOA inference envelope.
pub(crate) fn clerk_envelope(request_id: &str, jev_request: &[u8]) -> Vec<u8> {
    let payload = String::from_utf8_lossy(jev_request);
    let data = format!(
        "{{\"schema\":{},\"request_id\":{},\"payload\":{payload}}}",
        quoted(REQUEST_SCHEMA),
        quoted(request_id)
    );
    send_message(1, "clerk-batch-1", &data)
}

/// Sends `body` to `agent` as A2A 1.0 and returns the task the reply carries.
pub(crate) async fn ask<H: Handler>(agent: &H, body: &[u8]) -> Result<Object, String> {
    let reply = dispatch(agent, CAPS, Some("1.0"), body, artifact::limits()).await;
    let raw = reply
        .body
        .whole()
        .ok_or("the agent streamed instead of answering")?;
    let document = json::decode(raw, artifact::limits()).map_err(|e| format!("reply: {e:?}"))?;
    let Value::Object(envelope) = document else {
        return Err("the reply is not a JSON-RPC object".into());
    };
    if let Some(error) = envelope.get("error") {
        return Err(format!(
            "the agent refused: {}",
            String::from_utf8_lossy(&json::encode(error))
        ));
    }
    match envelope.get("result").and_then(|r| object(r)?.get("task")) {
        Some(Value::Object(task)) => Ok(task.clone()),
        _ => Err("the reply carries no task".into()),
    }
}

fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(o) => Some(o),
        _ => None,
    }
}

/// The task's state and its first artifact.
pub(crate) fn first_artifact(task: &Object) -> Result<(String, A2aObject), String> {
    let state = task
        .get("status")
        .and_then(object)
        .and_then(|s| s.get("state"))
        .map_or_else(String::new, |s| match s {
            Value::String(s) => s.to_string(),
            _ => String::new(),
        });
    let Some(Value::Array(artifacts)) = task.get("artifacts") else {
        return Err(format!("the task ({state}) carries no artifact"));
    };
    let first = artifacts
        .first()
        .ok_or("the task's artifact list is empty")?;
    let made = A2aObject::from_value("Artifact", first.clone()).map_err(|e| format!("{e:?}"))?;
    Ok((state, made))
}

/// What the controller decides for one invoice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Pay on normal terms.
    Approve,
    /// Ask the person who ordered it before paying.
    Confirm,
    /// Hold for the controller.
    Hold,
    /// Already paid: do not pay again.
    Reject,
}

impl Decision {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Confirm => "confirm",
            Self::Hold => "hold",
            Self::Reject => "reject",
        }
    }
}

/// The auditor's three typed answers about one invoice, and the controller's decision.
#[derive(Debug)]
pub(crate) struct Review {
    pub(crate) invoice: &'static Invoice,
    pub(crate) duplicate: f64,
    pub(crate) category: String,
    pub(crate) category_confidence: f64,
    pub(crate) risk: usize,
    pub(crate) risk_score: f64,
    pub(crate) risk_confidence: f64,
    pub(crate) decision: Decision,
}

/// The legend position with the highest probability: the risk level Jev finds most likely.
fn likeliest(probabilities: &[(Box<str>, hoa_core::Probability)]) -> Option<usize> {
    probabilities
        .iter()
        .max_by(|a, b| a.1.get().total_cmp(&b.1.get()))
        .and_then(|(key, _)| key.parse().ok())
        .filter(|&i| i < RISK.len())
}

/// The controller's policy. It is the desk's, not HOA's: HOA only hands it typed answers.
/// A duplicate that Jev finds more likely than not is rejected; otherwise the likeliest risk
/// level decides.
const fn decide(duplicate: f64, risk: usize) -> Decision {
    if duplicate > 0.5 {
        return Decision::Reject;
    }
    match risk {
        0 => Decision::Approve,
        1 => Decision::Confirm,
        _ => Decision::Hold,
    }
}

/// One invoice's review from Jev's validated response.
fn review(n: usize, invoice: &'static Invoice, response: &Response) -> Result<Review, String> {
    let find = |suffix: &str| {
        let name = format!("inv{n}_{suffix}");
        response
            .answers()
            .find(|(id, _)| id.as_str() == name)
            .map(|(_, answer)| answer)
            .ok_or(format!("Jev left out {name}"))
    };
    let Typed::Noul { noul } = find("duplicate")? else {
        return Err(format!("inv{n}_duplicate is not a Noul"));
    };
    let Typed::Choice {
        choice, confidence, ..
    } = find("category")?
    else {
        return Err(format!("inv{n}_category is not a Choice"));
    };
    let Typed::Score {
        score,
        probabilities,
        confidence: risk_confidence,
        ..
    } = find("risk")?
    else {
        return Err(format!("inv{n}_risk is not a Score"));
    };
    let risk = likeliest(probabilities).ok_or(format!("inv{n}_risk has no likeliest level"))?;
    let known = CATEGORIES.iter().any(|(key, _)| *key == &**choice);
    if !known {
        return Err(format!(
            "inv{n}_category chose {choice}, not a category on the list"
        ));
    }
    Ok(Review {
        invoice,
        duplicate: noul.get(),
        category: choice.to_string(),
        category_confidence: confidence.get(),
        risk,
        risk_score: *score,
        risk_confidence: risk_confidence.get(),
        decision: decide(noul.get(), risk),
    })
}

/// Every invoice's review, in inbox order.
pub(crate) fn reviews(response: &Response) -> Result<Vec<Review>, String> {
    INBOX
        .iter()
        .enumerate()
        .map(|(n, invoice)| review(n, invoice, response))
        .collect()
}

/// The treasurer: an A2A agent that schedules the payments the controller approved.
#[derive(Debug, Default)]
pub(crate) struct Treasurer;

impl Treasurer {
    /// The payment run for a message whose data part lists `payments`.
    fn run(params: &A2aObject) -> Result<Answer, ErrorCode> {
        let payments = payments(params).ok_or(ErrorCode::InvalidParams)?;
        let total: u64 = payments.iter().map(|(_, cents)| cents).sum();
        let ids: Vec<String> = payments.iter().map(|(id, _)| quoted(id)).collect();
        let body = format!(
            "{{\"task\":{{\"id\":\"treasury-run-1\",\"contextId\":\"countinghouse\",\
             \"status\":{{\"state\":\"TASK_STATE_COMPLETED\"}},\"artifacts\":[{{\
             \"artifactId\":\"payment-run-1\",\"name\":\"payment-run\",\"parts\":[{{\"data\":\
             {{\"scheduled\":[{}],\"count\":{},\"total_cents\":{total}}},\
             \"mediaType\":\"application/json\"}}]}}]}}}}",
            ids.join(","),
            payments.len()
        );
        A2aObject::decode("SendMessageResponse", body.as_bytes(), artifact::limits())
            .map(Answer::Object)
            .map_err(|_| ErrorCode::Internal)
    }
}

/// `(invoice id, cents)` for each entry of the message's `payments` data part.
fn payments(params: &A2aObject) -> Option<Vec<(String, u64)>> {
    let message = object(params.document())?.get("message").and_then(object)?;
    let Some(Value::Array(parts)) = message.get("parts") else {
        return None;
    };
    let data = parts
        .first()
        .and_then(object)?
        .get("data")
        .and_then(object)?;
    let Some(Value::Array(list)) = data.get("payments") else {
        return None;
    };
    list.iter()
        .map(|entry| {
            let entry = object(entry)?;
            let id = match entry.get("invoice")? {
                Value::String(s) => s.to_string(),
                _ => return None,
            };
            let cents = match entry.get("cents")? {
                Value::Number(n) => n.text().parse().ok()?,
                _ => return None,
            };
            Some((id, cents))
        })
        .collect()
}

impl Handler for Treasurer {
    fn handle(
        &self,
        op: &'static Operation,
        params: A2aObject,
    ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
        let answer = match op.rpc {
            "SendMessage" => Self::run(&params),
            _ => Err(ErrorCode::UnsupportedOperation),
        };
        core::future::ready(answer)
    }
}

/// The controller's message to the treasurer: the approved invoices.
pub(crate) fn payment_order(approved: &[&Review]) -> Vec<u8> {
    let list: Vec<String> = approved
        .iter()
        .map(|r| {
            format!(
                "{{\"invoice\":{},\"cents\":{}}}",
                quoted(r.invoice.id),
                r.invoice.cents
            )
        })
        .collect();
    send_message(
        2,
        "controller-payments-1",
        &format!("{{\"payments\":[{}]}}", list.join(",")),
    )
}
