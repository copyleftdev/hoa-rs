//! One day across the network: cards checked, orders triaged, routed, reviewed and filled.

use core::fmt::Write as _;

use hoa_jev_client::JevClient;

use crate::cards::{self, Checked};
use crate::formulary::{self, Order, REGIONS, URGENCY, quoted, region};
use crate::pharmacy::Pharmacy;
use crate::router::{self, Route, Step, Triage, rpc};

/// What happened to one order.
#[derive(Debug)]
pub(crate) struct Filed {
    pub(crate) order: &'static Order,
    pub(crate) triage: Triage,
    pub(crate) route: Route,
    /// The pharmacist's decision and note, when the order was held for review.
    pub(crate) review: Option<(bool, &'static str)>,
    pub(crate) steps: Vec<Step>,
    pub(crate) result: String,
}

/// The whole day.
#[derive(Debug)]
pub(crate) struct Day {
    pub(crate) cards: Vec<Checked>,
    pub(crate) requested: String,
    pub(crate) model: String,
    pub(crate) usage: String,
    pub(crate) questions: usize,
    pub(crate) orders: Vec<Filed>,
    pub(crate) raw: Vec<u8>,
}

/// Holds the order for a pharmacist, then fills it if the pharmacist releases it.
async fn reviewed(
    pharmacy: &Pharmacy,
    order: &Order,
    data: &str,
    steps: &mut Vec<Step>,
) -> Result<(bool, &'static str), String> {
    let held = router::send(
        pharmacy,
        &rpc("SendMessage", &format!("router-{}", order.id), None, data),
    )
    .await?;
    let (id, state, note) = router::task_status(&held);
    steps.push(Step { state, note });
    let (dispense, note) = formulary::pharmacist(order.id);
    let answer = format!("{{\"dispense\":{dispense},\"note\":{}}}", quoted(note));
    let message = format!("pharmacist-{}", order.id);
    let released =
        router::send(pharmacy, &rpc("SendMessage", &message, Some(&id), &answer)).await?;
    let (_, state, note_back) = router::task_status(&released);
    steps.push(Step {
        state,
        note: note_back,
    });
    if dispense {
        let fill = rpc(
            "SendStreamingMessage",
            &format!("router-fill-{}", order.id),
            Some(&id),
            data,
        );
        steps.extend(router::fill(pharmacy, &fill).await?);
    }
    Ok((dispense, note))
}

async fn file(
    order: &'static Order,
    triage: Triage,
    trusted: &[&str],
    pharmacies: &[Pharmacy],
) -> Result<Filed, String> {
    let route = router::route(order, &triage, trusted);
    let mut filed = Filed {
        order,
        triage,
        route,
        review: None,
        steps: Vec::new(),
        result: String::new(),
    };
    let Some(to) = filed.route.to else {
        filed.result = filed.route.reason.clone();
        return Ok(filed);
    };
    let pharmacy = pharmacies
        .iter()
        .find(|p| p.region.key == to)
        .ok_or("no pharmacy for the route")?;
    if filed.triage.review > 0.5 {
        let reason = "Jev raised an interaction or dosing concern: a pharmacist must review it";
        let data = router::order_data(order, &filed.triage, &filed.route.fields, Some(reason));
        let decision = reviewed(pharmacy, order, &data, &mut filed.steps).await?;
        filed.result = if decision.0 {
            "Filled after pharmacist review"
        } else {
            "Not dispensed: pharmacist decision"
        }
        .into();
        filed.review = Some(decision);
    } else {
        let data = router::order_data(order, &filed.triage, &filed.route.fields, None);
        let body = rpc(
            "SendStreamingMessage",
            &format!("router-fill-{}", order.id),
            None,
            &data,
        );
        filed.steps = router::fill(pharmacy, &body).await?;
        filed.result = format!("Filled by {}", region(to).map_or(to, |r| r.name));
    }
    Ok(filed)
}

/// Runs the day with `jev` answering the triage agent.
pub(crate) async fn day(jev: JevClient, max_bytes: usize) -> Result<Day, String> {
    let cards = cards::check_all()?;
    let trusted: Vec<&str> = REGIONS
        .iter()
        .filter(|r| cards.iter().any(|c| c.region == r.key && c.trusted))
        .map(|r| r.key)
        .collect();
    let response = router::triage(jev, max_bytes).await?;
    let pharmacies: Vec<Pharmacy> = REGIONS.iter().map(Pharmacy::new).collect();
    let mut orders = Vec::new();
    for (n, order) in router::orders().iter().enumerate() {
        let triage = router::triage_of(n, &response)?;
        orders.push(file(order, triage, &trusted, &pharmacies).await?);
    }
    Ok(Day {
        cards,
        requested: response.requested().as_str().to_owned(),
        model: response.model().as_str().to_owned(),
        usage: String::from_utf8_lossy(&hoa_core::json::encode(&hoa_core::json::Value::Object(
            response.usage().clone(),
        )))
        .into_owned(),
        questions: response.answers().count(),
        orders,
        raw: response.raw().to_vec(),
    })
}

/// The day as text for a terminal.
pub(crate) fn report(mode: &str, day: &Day) -> String {
    let mut out = String::new();
    let _w = writeln!(
        out,
        "Apothecary: {} orders across {} regions, {mode} run",
        day.orders.len(),
        REGIONS.len()
    );
    let _w = writeln!(
        out,
        "Fictional patients and rules; not medical advice. Jev flags, a pharmacist decides.\n"
    );
    for c in &day.cards {
        let mark = if c.trusted { "trusted" } else { "REFUSED" };
        let _w = writeln!(
            out,
            "card  {:<22} kid {:<14} {:<20} {mark}",
            c.name, c.kid, c.outcome
        );
    }
    let _w = writeln!(
        out,
        "\ntriage: {} typed questions in one Jev request ({}), answered by {}, usage {}\n",
        day.questions, day.requested, day.model, day.usage
    );
    for f in &day.orders {
        let t = &f.triage;
        let _w = writeln!(
            out,
            "{}  {:<10} complete {:.2}  {:<10} {:<15} review {:.2}\n         -> {}",
            f.order.id,
            f.order.home,
            t.complete,
            t.handling,
            URGENCY.get(t.urgency).copied().unwrap_or("?"),
            t.review,
            f.route.reason
        );
        if let Some((_, note)) = f.review {
            let _w = writeln!(out, "         pharmacist: {note}");
        }
        for s in &f.steps {
            let _w = writeln!(out, "         {:<26} {}", s.state, s.note);
        }
        let _w = writeln!(out, "         = {}\n", f.result);
    }
    out
}

fn steps_json(steps: &[Step]) -> String {
    let items: Vec<String> = steps
        .iter()
        .map(|s| {
            format!(
                "{{\"state\":{},\"note\":{}}}",
                quoted(&s.state),
                quoted(&s.note)
            )
        })
        .collect();
    items.join(",")
}

fn filed_json(f: &Filed) -> String {
    let t = &f.triage;
    let fields: Vec<String> = f.route.fields.iter().map(|x| quoted(x)).collect();
    let review = f.review.map_or_else(
        || "null".to_owned(),
        |(dispense, note)| format!("{{\"dispense\":{dispense},\"note\":{}}}", quoted(note)),
    );
    format!(
        "{{\"id\":{},\"home\":{},\"patient\":{},\"prescription\":{},\"current\":{},\"complete\":{},\
         \"handling\":{},\"handling_confidence\":{},\"urgency\":{},\"urgency_label\":{},\"review\":{},\
         \"to\":{},\"reason\":{},\"fields\":[{}],\"pharmacist\":{review},\"steps\":[{}],\"result\":{}}}",
        quoted(f.order.id),
        quoted(f.order.home),
        quoted(f.order.patient),
        quoted(f.order.prescription),
        quoted(f.order.current),
        t.complete,
        quoted(&t.handling),
        t.handling_confidence,
        t.urgency,
        quoted(URGENCY.get(t.urgency).copied().unwrap_or("")),
        t.review,
        f.route.to.map_or_else(|| "null".to_owned(), quoted),
        quoted(&f.route.reason),
        fields.join(","),
        steps_json(&f.steps),
        quoted(&f.result)
    )
}

/// The day as JSON: the site's replay is drawn from this.
pub(crate) fn transcript(mode: &str, day: &Day) -> String {
    let cards: Vec<String> = day
        .cards
        .iter()
        .map(|c| {
            format!(
                "{{\"name\":{},\"region\":{},\"kid\":{},\"outcome\":{},\"trusted\":{}}}",
                quoted(&c.name),
                quoted(c.region),
                quoted(&c.kid),
                quoted(c.outcome),
                c.trusted
            )
        })
        .collect();
    let orders: Vec<String> = day.orders.iter().map(filed_json).collect();
    format!(
        "{{\"schema\":\"apothecary/transcript/1\",\"run\":{},\"requested\":{},\"model\":{},\"usage\":{},\
         \"questions\":{},\"cards\":[{}],\"orders\":[{}]}}\n",
        quoted(mode),
        quoted(&day.requested),
        quoted(&day.model),
        day.usage,
        day.questions,
        cards.join(","),
        orders.join(",")
    )
}
