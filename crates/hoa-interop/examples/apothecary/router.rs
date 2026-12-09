//! The router: triage through Jev, then each order to the region that may fill it, through a
//! pharmacist when Jev raises a concern.

use core::num::NonZeroUsize;

use hoa_a2a_client::feed::{Delivery, EventFeed, FeedLimits};
use hoa_a2a_server::{Capabilities, Handler, dispatch};
use hoa_a2a_types::stream::{StreamCheck, StreamOutcome, item_of};
use hoa_a2a_types::wire::A2aObject;
use hoa_codec::sse::SseLimits;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};
use hoa_interop::artifact::{self, Outcome};
use hoa_interop::envelope::REQUEST_SCHEMA;
use hoa_interop::service::InferenceServiceAdapter;
use hoa_jev_client::JevClient;
use hoa_jev_types::{Answer as Typed, RequestOptions, Response, validate_request};

use crate::formulary::{self, HANDLING, ORDERS, Order, URGENCY, quoted, region};
use crate::pharmacy::{Pharmacy, object, text};

const CAPS: Capabilities = Capabilities {
    streaming: true,
    push_notifications: false,
    extended_agent_card: false,
};

/// The JSON-RPC request for `method` carrying `data` as its one data part.
pub(crate) fn rpc(method: &str, message_id: &str, task: Option<&str>, data: &str) -> Vec<u8> {
    let task = task.map_or_else(String::new, |t| {
        format!(",\"taskId\":{},\"contextId\":\"apothecary\"", quoted(t))
    });
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{{\"message\":{{\"messageId\":{},\
         \"role\":\"ROLE_USER\"{task},\"parts\":[{{\"data\":{data},\"mediaType\":\"application/json\"}}]}}}}}}",
        quoted(message_id)
    )
    .into_bytes()
}

/// Sends a `SendMessage` and returns the reply's task.
pub(crate) async fn send<H: Handler>(agent: &H, body: &[u8]) -> Result<Object, String> {
    let reply = dispatch(agent, CAPS, Some("1.0"), body, artifact::limits()).await;
    let raw = reply
        .body
        .whole()
        .ok_or("expected one reply, got a stream")?;
    let Value::Object(envelope) =
        json::decode(raw, artifact::limits()).map_err(|e| format!("{e:?}"))?
    else {
        return Err("reply is not an object".into());
    };
    if let Some(error) = envelope.get("error") {
        return Err(format!(
            "refused: {}",
            String::from_utf8_lossy(&json::encode(error))
        ));
    }
    match envelope
        .get("result")
        .and_then(object)
        .and_then(|r| r.get("task"))
    {
        Some(Value::Object(task)) => Ok(task.clone()),
        _ => Err("the reply carries no task".into()),
    }
}

/// A status object's state and the text of its message.
fn status_parts(status: Option<&Object>) -> (String, String) {
    let note = status
        .and_then(|s| s.get("message"))
        .and_then(object)
        .and_then(|m| match m.get("parts") {
            Some(Value::Array(parts)) => {
                parts.first().and_then(object).and_then(|p| text(p, "text"))
            }
            _ => None,
        })
        .unwrap_or("");
    (
        status
            .and_then(|s| text(s, "state"))
            .unwrap_or("")
            .to_owned(),
        note.to_owned(),
    )
}

/// The task's id, state and status note.
pub(crate) fn task_status(task: &Object) -> (String, String, String) {
    let (state, note) = status_parts(task.get("status").and_then(object));
    (text(task, "id").unwrap_or("").to_owned(), state, note)
}

/// The triage agent's answer: Jev's validated response to `formulary::request()`.
pub(crate) async fn triage(jev: JevClient, max_bytes: usize) -> Result<Response, String> {
    let raw = formulary::request();
    let request = validate_request(&raw, RequestOptions::default())
        .map_err(|r| format!("triage request invalid: {} at {}", r.code.name(), r.at))?;
    let agent = InferenceServiceAdapter::new(jev, RequestOptions::default());
    let data = format!(
        "{{\"schema\":{},\"request_id\":\"triage-1\",\"payload\":{}}}",
        quoted(REQUEST_SCHEMA),
        String::from_utf8_lossy(&raw)
    );
    let task = send(&agent, &rpc("SendMessage", "router-triage-1", None, &data)).await?;
    let Some(Value::Array(artifacts)) = task.get("artifacts") else {
        return Err("triage task has no artifact".into());
    };
    let first = artifacts.first().ok_or("triage artifact list is empty")?;
    let made = A2aObject::from_value("Artifact", first.clone()).map_err(|e| format!("{e:?}"))?;
    let decoded = artifact::decode(&made).map_err(|e| format!("{e:?}"))?;
    if let Outcome::Failed(error) = &decoded.outcome {
        let text =
            String::from_utf8_lossy(&json::encode(&Value::Object(error.clone()))).into_owned();
        return Err(format!("triage's Jev call failed: {text}"));
    }
    decoded
        .response(&request, max_bytes)
        .ok_or("the triage artifact holds no response")?
        .map_err(|r| format!("Jev's answer was refused: {}", r.refusal.code.name()))
}

/// Jev's four typed answers about one order.
#[derive(Debug)]
pub(crate) struct Triage {
    pub(crate) complete: f64,
    pub(crate) handling: String,
    pub(crate) handling_confidence: f64,
    pub(crate) urgency: usize,
    pub(crate) review: f64,
}

fn likeliest(probabilities: &[(Box<str>, hoa_core::Probability)], len: usize) -> Option<usize> {
    probabilities
        .iter()
        .max_by(|a, b| a.1.get().total_cmp(&b.1.get()))
        .and_then(|(key, _)| key.parse().ok())
        .filter(|&i| i < len)
}

pub(crate) fn triage_of(n: usize, response: &Response) -> Result<Triage, String> {
    let find = |suffix: &str| {
        let name = format!("ord{n}_{suffix}");
        response
            .answers()
            .find(|(id, _)| id.as_str() == name)
            .map(|(_, a)| a)
            .ok_or(format!("Jev left out {name}"))
    };
    let (Typed::Noul { noul: complete }, Typed::Noul { noul: review }) =
        (find("complete")?, find("review")?)
    else {
        return Err(format!("ord{n}: complete and review must be Nouls"));
    };
    let Typed::Choice {
        choice, confidence, ..
    } = find("handling")?
    else {
        return Err(format!("ord{n}_handling is not a Choice"));
    };
    let Typed::Score { probabilities, .. } = find("urgency")? else {
        return Err(format!("ord{n}_urgency is not a Score"));
    };
    if !HANDLING.iter().any(|(k, _)| *k == &**choice) {
        return Err(format!("ord{n}_handling chose {choice}, not on the list"));
    }
    Ok(Triage {
        complete: complete.get(),
        handling: choice.to_string(),
        handling_confidence: confidence.get(),
        urgency: likeliest(probabilities, URGENCY.len())
            .ok_or(format!("ord{n}_urgency has no likeliest level"))?,
        review: review.get(),
    })
}

/// Where an order goes and why, and which fields leave the router.
#[derive(Debug)]
pub(crate) struct Route {
    pub(crate) to: Option<&'static str>,
    pub(crate) reason: String,
    pub(crate) fields: Vec<&'static str>,
}

/// The network's routing rules. They are this example's, not HOA's.
pub(crate) fn route(order: &Order, t: &Triage, trusted: &[&str]) -> Route {
    let none = |reason: String| Route {
        to: None,
        reason,
        fields: Vec::new(),
    };
    if t.complete <= 0.5 {
        return none("Incomplete prescription: returned to the prescriber".into());
    }
    let (controlled, cold) = (t.handling == "controlled", t.handling == "cold_chain");
    let can = |key: &str| {
        region(key).is_some_and(|r| {
            trusted.contains(&r.key) && (!controlled || r.controlled) && (!cold || r.cold_chain)
        })
    };
    let Some(home) = region(order.home) else {
        return none(format!("Unknown home region {}", order.home));
    };
    if can(home.key) {
        let why = format!("Routed to the patient's home region, {}", home.name);
        return Route {
            to: Some(home.key),
            reason: why,
            fields: vec!["token", "name", "prescription", "medicines"],
        };
    }
    if home.residency {
        let lacks = if cold && !home.cold_chain {
            "has no cold-chain capacity today"
        } else {
            "cannot fill it"
        };
        return none(format!(
            "{} {lacks}, and its patient records stay in the region: held there",
            home.name
        ));
    }
    let lacks = if cold && !home.cold_chain {
        "no cold-chain capacity today"
    } else {
        "cannot fill it"
    };
    match formulary::REGIONS
        .iter()
        .find(|r| r.key != home.key && can(r.key))
    {
        Some(other) => Route {
            to: Some(other.key),
            reason: format!(
                "{} has {lacks}: rerouted to {} without the patient's name",
                home.name, other.name
            ),
            fields: vec!["token", "prescription", "medicines"],
        },
        None => none(format!(
            "No trusted region can fill it ({} has {lacks})",
            home.name
        )),
    }
}

/// The order as the receiving region sees it: only `fields`.
pub(crate) fn order_data(
    order: &Order,
    t: &Triage,
    fields: &[&str],
    reason: Option<&str>,
) -> String {
    let mut out = format!(
        "{{\"order\":{},\"home\":{},\"handling\":{}",
        quoted(order.id),
        quoted(order.home),
        quoted(&t.handling)
    );
    for field in fields {
        let (key, value) = match *field {
            "token" => ("patient", order.patient),
            "name" => ("patient_details", order.private),
            "prescription" => ("prescription", order.prescription),
            _ => ("current_medicines", order.current),
        };
        out.push_str(&format!(",{}:{}", quoted(key), quoted(value)));
    }
    if let Some(reason) = reason {
        out.push_str(&format!(",\"reason\":{}", quoted(reason)));
    }
    out.push('}');
    out
}

/// One step of a fill as the router read it from the stream.
#[derive(Debug)]
pub(crate) struct Step {
    pub(crate) state: String,
    pub(crate) note: String,
}

fn step_of(result: &Object) -> Option<Step> {
    if let Some(update) = result.get("statusUpdate").and_then(object) {
        let (state, note) = status_parts(update.get("status").and_then(object));
        return Some(Step { state, note });
    }
    if let Some(task) = result.get("task").and_then(object) {
        let (_, state, note) = task_status(task);
        return Some(Step { state, note });
    }
    result.get("artifactUpdate").map(|_| Step {
        state: "ARTIFACT".into(),
        note: "Dispense record".into(),
    })
}

/// Fills an order through `pharmacy`, reading the stream with `EventFeed` and `StreamCheck`.
pub(crate) async fn fill(pharmacy: &Pharmacy, body: &[u8]) -> Result<Vec<Step>, String> {
    let reply = dispatch(pharmacy, CAPS, Some("1.0"), body, artifact::limits()).await;
    let raw = reply.body.whole().ok_or("the stream came back unframed")?;
    let limits = FeedLimits {
        sse: SseLimits {
            max_event_bytes: 1 << 20,
            max_stream_buffer_bytes: 1 << 20,
        },
        json: ResourceLimits::JEV_REQUEST,
        max_events: NonZeroUsize::new(64).unwrap_or(NonZeroUsize::MIN),
    };
    let mut deliveries: Vec<Delivery> = Vec::new();
    EventFeed::new(limits)
        .feed(raw, &mut deliveries)
        .map_err(|e| format!("stream: {e:?}"))?;
    let mut check = StreamCheck::new();
    let mut steps = Vec::new();
    for d in &deliveries {
        if let Some(problem) = &d.problem {
            return Err(format!("stream event {} refused: {problem:?}", d.index));
        }
        let envelope =
            json::decode(d.data.as_bytes(), artifact::limits()).map_err(|e| format!("{e:?}"))?;
        let result = object(&envelope)
            .and_then(|e| e.get("result"))
            .ok_or("stream event has no result")?;
        check
            .push(item_of(result).ok_or("unknown stream item")?)
            .map_err(|c| format!("stream rule: {c:?}"))?;
        steps.extend(object(result).and_then(step_of));
    }
    match check.close() {
        Ok(StreamOutcome::Complete) => Ok(steps),
        other => Err(format!("the fill ended as {other:?}")),
    }
}

pub(crate) const fn orders() -> &'static [Order] {
    &ORDERS
}
