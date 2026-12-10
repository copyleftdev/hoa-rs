//! The round's loan applications and the desk's limits. The bank, borrowers and memos are
//! fictional; the limits are the example desk's own policy, not HOA's.

#[cfg(test)]
use hoa_core::json;
use hoa_core::json::{Object, Value};
#[cfg(test)]
use hoa_interop::artifact;

use crate::wire::{object, quoted, text};

/// The applications, one JSON record per line.
pub(crate) const APPLICATIONS: &str = include_str!("applications.ndjson");

/// The made-up funding round.
pub(crate) const ROUND: &str = "R-2027Q1";

/// The bank's cost of funds, in basis points a year: every loan is valued against it.
pub(crate) const COST_OF_FUNDS_BP: u64 = 450;

/// Cash the round may lend, in dollars.
pub(crate) const FUNDING: u64 = 22_000_000;

/// Capital the round may use, in dollars: 8% of each loan's risk-weighted amount.
pub(crate) const CAPITAL: u64 = 1_900_000;

/// The capital the desk holds against each risk-weighted dollar, in percent.
pub(crate) const CAPITAL_PCT: u64 = 8;

/// Property-linked lending (commercial real estate and hotels) the round may add, in dollars.
pub(crate) const PROPERTY: u64 = 10_000_000;

/// The sectors that count toward `PROPERTY`.
pub(crate) const PROPERTY_SECTORS: [&str; 2] = ["commercial real estate", "hospitality"];

/// The highest yearly rate an application or a counter-offer may carry, in basis points.
pub(crate) const MAX_RATE_BP: u64 = 5_000;

/// At most this many applications in a round.
const MAX_LOANS: usize = 16;

/// One application.
#[derive(Debug, Clone)]
pub(crate) struct Loan {
    pub(crate) id: String,
    pub(crate) borrower: String,
    pub(crate) sector: String,
    /// Dollars.
    pub(crate) principal: u64,
    /// The yearly rate in basis points.
    pub(crate) rate_bp: u64,
    pub(crate) months: u64,
    /// Loss given default, in percent of the principal.
    pub(crate) lgd_pct: u64,
    pub(crate) risk_weight_pct: u64,
    pub(crate) memo: String,
}

impl Loan {
    /// Whether the loan counts toward the property limit.
    pub(crate) fn property(&self) -> bool {
        PROPERTY_SECTORS.contains(&self.sector.as_str())
    }

    /// The same loan at another yearly rate.
    pub(crate) fn at_rate(&self, rate_bp: u64) -> Self {
        Self {
            rate_bp,
            ..self.clone()
        }
    }
}

fn whole(o: &Object, key: &str) -> Option<u64> {
    match o.get(key) {
        Some(Value::Number(n)) => n.text().parse().ok(),
        _ => None,
    }
}

/// Reads one application, refusing a record with a field missing or out of range.
pub(crate) fn loan(o: &Object) -> Result<Loan, String> {
    let id = text(o, "id").ok_or("an application has no id")?;
    let field = |key: &str| whole(o, key).ok_or(format!("{id}: no whole-number {key}"));
    let loan = Loan {
        id: id.to_owned(),
        borrower: text(o, "borrower")
            .ok_or(format!("{id}: no borrower"))?
            .to_owned(),
        sector: text(o, "sector")
            .ok_or(format!("{id}: no sector"))?
            .to_owned(),
        principal: field("principal")?,
        rate_bp: field("rate_bp")?,
        months: field("months")?,
        lgd_pct: field("lgd_pct")?,
        risk_weight_pct: field("risk_weight_pct")?,
        memo: text(o, "memo").ok_or(format!("{id}: no memo"))?.to_owned(),
    };
    let in_range = (1..=100_000_000).contains(&loan.principal)
        && (1..=MAX_RATE_BP).contains(&loan.rate_bp)
        && (1..=360).contains(&loan.months)
        && (1..=100).contains(&loan.lgd_pct)
        && (1..=1_250).contains(&loan.risk_weight_pct);
    if !in_range {
        return Err(format!("{id}: a term is out of range"));
    }
    Ok(loan)
}

/// The applications as the intake agent's artifact data.
pub(crate) fn artifact_data() -> String {
    let records: Vec<&str> = APPLICATIONS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(MAX_LOANS)
        .collect();
    format!(
        "{{\"round\":{},\"applications\":[{}]}}",
        quoted(ROUND),
        records.join(",")
    )
}

/// Reads the intake agent's artifact back into loans.
pub(crate) fn from_artifact(data: &Object) -> Result<Vec<Loan>, String> {
    let loans = crate::wire::array(data, "applications")
        .iter()
        .map(|v| {
            object(v)
                .ok_or("an application is not an object".to_owned())
                .and_then(loan)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if loans.is_empty() || loans.len() > MAX_LOANS {
        return Err(format!(
            "{} applications, expected 1 to {MAX_LOANS}",
            loans.len()
        ));
    }
    Ok(loans)
}

/// Every application parses: a check on the fixture, used by the tests.
#[cfg(test)]
pub(crate) fn all() -> Vec<Loan> {
    let data = json::decode(artifact_data().as_bytes(), artifact::limits()).unwrap();
    from_artifact(object(&data).unwrap()).unwrap()
}

/// A yearly rate in basis points as a percentage (`7.10%`).
pub(crate) fn percent(bp: u64) -> String {
    format!("{}.{:02}%", bp / 100, bp % 100)
}

/// Dollars with thousands separators.
pub(crate) fn dollars(amount: u64) -> String {
    format!("${}", grouped(&amount.to_string()))
}

/// A decimal amount from agent-calc (`-8064.54`) as money (`-$8,064.54`).
pub(crate) fn money(decimal: &str) -> String {
    let (sign, unsigned) = decimal
        .strip_prefix('-')
        .map_or(("", decimal), |rest| ("-", rest));
    let (whole, cents) = unsigned.split_once('.').unwrap_or((unsigned, "00"));
    format!("{sign}${}.{cents}", grouped(whole))
}

fn grouped(digits: &str) -> String {
    let mut out = String::new();
    for (n, c) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
