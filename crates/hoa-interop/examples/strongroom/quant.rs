//! The quant's work, every number through agent-calc: price each loan, turn Jev's default
//! probability into a risk-adjusted value, choose the book with a binary linear program under the
//! desk's limits, and check the choice exactly.

use hoa_core::json::{Object, Value};

use crate::book::{CAPITAL, FUNDING, Loan, MAX_RATE_BP, PROPERTY};
use crate::calc::{self, Calls};
use crate::wire::{array, object, quoted, text};

/// What the committee hands the quant about one loan after the first Jev request.
#[derive(Debug, Clone)]
pub(crate) struct Ask {
    /// Jev's default probability as an exact rational expression.
    pub(crate) pd: String,
    /// Held for a credit officer: not fundable this round.
    pub(crate) hold: bool,
}

/// Prices every loan: the monthly payment and the value at the cost of funds.
pub(crate) fn price(calls: &Calls, loans: &[Loan]) -> Result<String, String> {
    let mut items = Vec::new();
    for loan in loans {
        let payment = calls.amount(&format!("payment-{}", loan.id), &calc::payment(loan))?;
        let value = calls.amount(&format!("value-{}", loan.id), &calc::value(loan))?;
        items.push(format!(
            "{{\"id\":{},\"payment\":{},\"value\":{}}}",
            quoted(&loan.id),
            quoted(&payment),
            quoted(&value)
        ));
    }
    Ok(format!("{{\"priced\":[{}]}}", items.join(",")))
}

/// The entry for `loan` in the array `key` of `data`.
pub(crate) fn entry<'a>(data: &'a Object, key: &str, loan: &Loan) -> Result<&'a Object, String> {
    array(data, key)
        .iter()
        .filter_map(object)
        .find(|v| text(v, "id") == Some(loan.id.as_str()))
        .ok_or(format!("no {key} entry for {}", loan.id))
}

/// A probability field of `o`, as an exact rational expression.
fn probability_of(o: &Object, key: &str) -> Result<String, String> {
    match o.get(key) {
        Some(Value::Number(p)) => calc::probability(p.value()),
        _ => Err(format!("no {key} probability")),
    }
}

/// Reads the committee's asks, one per loan, in the loans' order.
pub(crate) fn asks(data: &Object, loans: &[Loan]) -> Result<Vec<Ask>, String> {
    loans
        .iter()
        .map(|loan| {
            let v = entry(data, "verdicts", loan)?;
            Ok(Ask {
                pd: probability_of(v, "default").map_err(|e| format!("{}: {e}", loan.id))?,
                hold: matches!(v.get("hold"), Some(Value::Bool(true))),
            })
        })
        .collect()
}

/// Whether an amount from agent-calc is above zero.
pub(crate) fn positive(amount: &str) -> bool {
    !amount.starts_with('-') && amount.chars().any(|c| c.is_ascii_digit() && c != '0')
}

/// Whether an offer is the lowest whole basis point meeting the target: its margin is not
/// negative and the margin one basis point below is.
pub(crate) fn lowest(margin: &str, below: &str) -> bool {
    !margin.starts_with('-') && below.starts_with('-')
}

/// Prices a counter-offer: the lowest whole basis point at which the risk-adjusted value covers
/// the capital the loan uses. agent-calc's IRR seeds the rate; two exact checks prove it.
fn counter(calls: &Calls, loan: &Loan, pd: &str) -> Result<String, String> {
    let id = &loan.id;
    let target = calls.amount(
        &format!("target-payment-{id}"),
        &calc::target_payment(loan, pd),
    )?;
    let monthly = calls.irr(&format!("irr-{id}"), &calc::irr(loan, &target)?)?;
    let rate = calc::probability(monthly).map_err(|e| format!("{id}: IRR {e}"))?;
    let bp = calls.whole(&format!("offer-rate-{id}"), &calc::yearly_bp(&rate))?;
    if bp <= loan.rate_bp || bp > MAX_RATE_BP {
        return Err(format!("{id}: an offer at {bp} bp is out of range"));
    }
    let offer = loan.at_rate(bp);
    let margin = calls.amount(&format!("offer-meets-{id}"), &calc::margin(&offer, pd))?;
    let below = calls.amount(
        &format!("offer-minus-1bp-{id}"),
        &calc::margin(&loan.at_rate(bp - 1), pd),
    )?;
    if !lowest(&margin, &below) {
        return Err(format!(
            "{id}: {bp} bp is not the lowest rate meeting the target ({margin} at it, {below} one below)"
        ));
    }
    let payment = calls.amount(&format!("offer-payment-{id}"), &calc::payment(&offer))?;
    Ok(format!(
        "{{\"rate_bp\":{bp},\"payment\":{},\"margin\":{}}}",
        quoted(&payment),
        quoted(&margin)
    ))
}

/// Values each loan net of expected loss at the asked rate, and prices a counter-offer for each
/// loan worth no more than its expected loss that is not held.
pub(crate) fn offer(calls: &Calls, loans: &[Loan], asks: &[Ask]) -> Result<String, String> {
    let mut items = Vec::new();
    for (loan, ask) in loans.iter().zip(asks) {
        let expr = calc::risk_adjusted(loan, &ask.pd);
        let value = calls.amount(&format!("risk-adjusted-{}", loan.id), &expr)?;
        let offer = if ask.hold || positive(&value) {
            "null".to_owned()
        } else {
            counter(calls, loan, &ask.pd)?
        };
        items.push(format!(
            "{{\"id\":{},\"risk_adjusted\":{},\"offer\":{offer}}}",
            quoted(&loan.id),
            quoted(&value)
        ));
    }
    Ok(format!("{{\"loans\":[{}]}}", items.join(",")))
}

/// The capital a loan uses, in whole dollars; refuses a loan whose capital is not whole.
fn capital_dollars(loan: &Loan) -> Result<u64, String> {
    let scaled = loan
        .principal
        .checked_mul(loan.risk_weight_pct)
        .and_then(|x| x.checked_mul(crate::book::CAPITAL_PCT))
        .ok_or(format!("{}: capital overflows", loan.id))?;
    if !scaled.is_multiple_of(10_000) {
        return Err(format!("{}: capital is not whole dollars", loan.id));
    }
    Ok(scaled / 10_000)
}

/// The linear program: maximise the risk-adjusted value of the loans funded, one binary per loan,
/// within funding, capital and property; a pinned loan's variable is fixed at zero.
fn program(loans: &[Loan], values: &[String], pinned: &[bool]) -> Result<String, String> {
    let column = |f: &dyn Fn(&Loan) -> Result<u64, String>| -> Result<String, String> {
        let items = loans.iter().map(f).collect::<Result<Vec<_>, _>>()?;
        Ok(items
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(","))
    };
    let funding = column(&|l| Ok(l.principal))?;
    let capital = column(&capital_dollars)?;
    let property = column(&|l| Ok(if l.property() { l.principal } else { 0 }))?;
    let variables: Vec<&str> = pinned
        .iter()
        .map(|p| {
            if *p {
                "{\"kind\":\"binary\",\"lower\":0,\"upper\":0}"
            } else {
                "{\"kind\":\"binary\"}"
            }
        })
        .collect();
    Ok(format!(
        "{{\"intent\":\"solve_lp\",\"direction\":\"maximize\",\"objective\":[{}],\"constraints\":[\
         {{\"coefficients\":[{funding}],\"relation\":\"le\",\"rhs\":{FUNDING}}},\
         {{\"coefficients\":[{capital}],\"relation\":\"le\",\"rhs\":{CAPITAL}}},\
         {{\"coefficients\":[{property}],\"relation\":\"le\",\"rhs\":{PROPERTY}}}],\"variables\":[{}]}}",
        values.join(","),
        variables.join(",")
    ))
}

/// The loans the program funds: each variable must be 0 or 1, and a pinned loan 0.
fn chosen(reply: &Value, pinned: &[bool]) -> Result<Vec<bool>, String> {
    let picks = object(reply).map_or(&[][..], |r| array(r, "variables"));
    if picks.len() != pinned.len() {
        return Err("the program answered for a different number of loans".into());
    }
    picks
        .iter()
        .zip(pinned)
        .map(|(v, p)| {
            let x = match v {
                Value::Number(n) => n.value(),
                _ => return Err("a variable is not a number".to_owned()),
            };
            let fund = x > 0.5;
            if (x - if fund { 1.0 } else { 0.0 }).abs() > 1e-9 || (fund && *p) {
                return Err(format!("variable {x} is not a valid choice"));
            }
            Ok(fund)
        })
        .collect()
}

/// The room left under one limit, checked exactly: refuses a choice that breaks it.
fn room(calls: &Calls, name: &str, limit: u64, used: Vec<String>) -> Result<String, String> {
    let left = calls.amount(&format!("room-{name}"), &calc::room(limit, &used))?;
    if left.starts_with('-') {
        return Err(format!(
            "the program's choice breaks the {name} limit by {left}"
        ));
    }
    Ok(left)
}

/// What the book would earn from one loan, and how.
struct Worth {
    /// The expected value the program maximises, to the cent.
    value: String,
    /// The risk-adjusted value at the offer, for a counter-offered loan.
    at_offer: Option<String>,
    /// Not fundable: held, or worth nothing.
    pinned: bool,
}

/// One loan's worth: its risk-adjusted value at the asked rate, or for a counter-offer,
/// Jev's acceptance probability times the risk-adjusted value at the offer with Jev's new default
/// probability.
fn worth(calls: &Calls, loan: &Loan, term: &Object) -> Result<Worth, String> {
    let held = matches!(term.get("hold"), Some(Value::Bool(true)));
    let Some(Value::Number(bp)) = term.get("offer_bp") else {
        let value = text(term, "risk_adjusted")
            .ok_or(format!("{}: no risk-adjusted value", loan.id))?
            .to_owned();
        let pinned = held || !positive(&value);
        return Ok(Worth {
            value,
            at_offer: None,
            pinned,
        });
    };
    let bp: u64 = bp
        .text()
        .parse()
        .map_err(|_| format!("{}: offer rate", loan.id))?;
    if bp <= loan.rate_bp || bp > MAX_RATE_BP || held {
        return Err(format!("{}: the offer at {bp} bp is not valid", loan.id));
    }
    let pd = probability_of(term, "default").map_err(|e| format!("{}: {e}", loan.id))?;
    let accept = probability_of(term, "accept").map_err(|e| format!("{}: {e}", loan.id))?;
    let offer = loan.at_rate(bp);
    let at_offer = calls.amount(
        &format!("offer-risk-adjusted-{}", loan.id),
        &calc::risk_adjusted(&offer, &pd),
    )?;
    let value = calls.amount(
        &format!("expected-{}", loan.id),
        &calc::expected(&accept, &at_offer)?,
    )?;
    Ok(Worth {
        pinned: !positive(&value),
        value,
        at_offer: Some(at_offer),
    })
}

/// The room under each limit for the loans `picked`, checked exactly.
fn rooms(calls: &Calls, picked: &[&Loan]) -> Result<[String; 3], String> {
    let funding = room(
        calls,
        "funding",
        FUNDING,
        picked.iter().map(|l| calc::int(l.principal)).collect(),
    )?;
    let capital = room(
        calls,
        "capital",
        CAPITAL,
        picked.iter().map(|l| calc::capital(l)).collect(),
    )?;
    let property_used = picked
        .iter()
        .filter(|l| l.property())
        .map(|l| calc::int(l.principal));
    let property = room(calls, "property", PROPERTY, property_used.collect())?;
    Ok([funding, capital, property])
}

/// Values each loan, picks the book with the linear program and checks it.
pub(crate) fn allocate(calls: &Calls, loans: &[Loan], data: &Object) -> Result<String, String> {
    let worths = loans
        .iter()
        .map(|loan| worth(calls, loan, entry(data, "terms", loan)?))
        .collect::<Result<Vec<_>, _>>()?;
    let values: Vec<String> = worths.iter().map(|w| w.value.clone()).collect();
    let pinned: Vec<bool> = worths.iter().map(|w| w.pinned).collect();
    let reply = calls.call(
        "book",
        "linear",
        &program(loans, &values, &pinned)?,
        "optimal",
    )?;
    let fund = chosen(&reply, &pinned)?;
    let picked: Vec<&Loan> = loans
        .iter()
        .zip(&fund)
        .filter(|(_, f)| **f)
        .map(|(l, _)| l)
        .collect();
    let [funding, capital, property] = rooms(calls, &picked)?;
    let picked_values: Vec<String> = values
        .iter()
        .zip(&fund)
        .filter(|(_, f)| **f)
        .map(|(v, _)| v.clone())
        .collect();
    let total = calls.amount("book-value", &calc::sum_of_cents(&picked_values)?)?;
    let items: Vec<String> = loans
        .iter()
        .zip(worths.iter().zip(&fund))
        .map(|(l, (w, f))| {
            let at_offer = w.at_offer.as_deref().map_or("null".to_owned(), quoted);
            format!(
                "{{\"id\":{},\"value\":{},\"at_offer\":{at_offer},\"fund\":{f}}}",
                quoted(&l.id),
                quoted(&w.value)
            )
        })
        .collect();
    Ok(format!(
        "{{\"loans\":[{}],\"room\":{{\"funding\":{},\"capital\":{},\"property\":{}}},\"book_value\":{}}}",
        items.join(","),
        quoted(&funding),
        quoted(&capital),
        quoted(&property),
        quoted(&total)
    ))
}
