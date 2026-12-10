//! The quant's work, every number through agent-calc: price each loan, turn Jev's default
//! probability into a risk-adjusted value, choose the book with a binary linear program under the
//! desk's limits, and check the choice exactly.

use hoa_core::json::{Object, Value};

use crate::book::{CAPITAL, FUNDING, Loan, PROPERTY};
use crate::calc::{self, Calls};
use crate::wire::{array, object, quoted, text};

/// What the committee hands the quant about one loan.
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

/// Reads the committee's asks, one per loan, in the loans' order.
pub(crate) fn asks(data: &Object, loans: &[Loan]) -> Result<Vec<Ask>, String> {
    let verdicts = array(data, "verdicts");
    loans
        .iter()
        .map(|loan| {
            let v = verdicts
                .iter()
                .filter_map(object)
                .find(|v| text(v, "id") == Some(loan.id.as_str()))
                .ok_or(format!("no verdict for {}", loan.id))?;
            let Some(Value::Number(pd)) = v.get("default") else {
                return Err(format!("{}: no default probability", loan.id));
            };
            Ok(Ask {
                pd: calc::probability(pd.value())?,
                hold: matches!(v.get("hold"), Some(Value::Bool(true))),
            })
        })
        .collect()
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
/// within funding, capital and property; a held loan's variable is fixed at zero.
fn program(loans: &[Loan], values: &[String], asks: &[Ask]) -> Result<String, String> {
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
    let variables: Vec<&str> = asks
        .iter()
        .map(|a| {
            if a.hold {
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

/// The loans the program funds: each variable must be 0 or 1, and a held loan 0.
fn chosen(reply: &Value, asks: &[Ask]) -> Result<Vec<bool>, String> {
    let picks = object(reply).map_or(&[][..], |r| array(r, "variables"));
    if picks.len() != asks.len() {
        return Err("the program answered for a different number of loans".into());
    }
    picks
        .iter()
        .zip(asks)
        .map(|(v, a)| {
            let x = match v {
                Value::Number(n) => n.value(),
                _ => return Err("a variable is not a number".to_owned()),
            };
            let fund = x > 0.5;
            if (x - if fund { 1.0 } else { 0.0 }).abs() > 1e-9 || (fund && a.hold) {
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

/// Values each loan net of expected loss, picks the book and checks it.
pub(crate) fn allocate(calls: &Calls, loans: &[Loan], asks: &[Ask]) -> Result<String, String> {
    let mut values = Vec::new();
    for (loan, ask) in loans.iter().zip(asks) {
        let expr = calc::risk_adjusted(loan, &ask.pd);
        values.push(calls.amount(&format!("risk-adjusted-{}", loan.id), &expr)?);
    }
    let reply = calls.call("book", "linear", &program(loans, &values, asks)?, "optimal")?;
    let fund = chosen(&reply, asks)?;
    let picked: Vec<&Loan> = loans
        .iter()
        .zip(&fund)
        .filter(|(_, f)| **f)
        .map(|(l, _)| l)
        .collect();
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
    let picked_values: Vec<String> = values
        .iter()
        .zip(&fund)
        .filter(|(_, f)| **f)
        .map(|(v, _)| v.clone())
        .collect();
    let total = calls.amount("book-value", &calc::sum_of_cents(&picked_values)?)?;
    let items: Vec<String> = loans
        .iter()
        .zip(values.iter().zip(&fund))
        .map(|(l, (v, f))| {
            format!(
                "{{\"id\":{},\"risk_adjusted\":{},\"fund\":{f}}}",
                quoted(&l.id),
                quoted(v)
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
