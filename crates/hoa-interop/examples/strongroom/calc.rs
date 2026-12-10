//! The quant's tool: agent-calc (<https://github.com/copyleftdev/agent-calc>), an exact
//! calculator for agents. Each call is one process, a JSON request on its input and a JSON reply
//! on its output. Money is exact rational arithmetic rounded to the cent; only the portfolio
//! choice is a linear program in floating point, and the desk checks its answer exactly.
//!
//! Live, the quant runs the `agent-calc` binary it is given. Recorded, it replays the replies of
//! a live run (`--save-calc`), and refuses any call whose request differs from the one recorded.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use hoa_core::json::{self, Value};
use hoa_interop::artifact;

use crate::book::{CAPITAL_PCT, COST_OF_FUNDS_BP, Loan};
use crate::wire::{encoded, object, text};

/// agent-calc's replies from a live run, one call per line.
const RECORDED: &str = include_str!("calc-results.ndjson");

/// The most one call may print: far above the ~2 KiB these replies take.
const MAX_REPLY_BYTES: u64 = 1 << 20;

/// At most this many calls in a run.
const MAX_CALLS: usize = 128;

/// The IRR solver's tolerance on a monthly rate. It only seeds the offer: two exact checks then
/// prove the offered whole basis point is the lowest that meets the target.
const IRR_TOLERANCE: f64 = 1e-12;

/// How the quant reaches agent-calc.
#[derive(Debug, Clone)]
pub(crate) enum Calculator {
    /// Run this `agent-calc` binary.
    Live(String),
    /// Replay the saved replies.
    Recorded,
}

/// The calculator and every call made through it.
#[derive(Debug)]
pub(crate) struct Calls {
    calculator: Calculator,
    /// Each call as a line of `calc-results.ndjson`.
    lines: Mutex<Vec<String>>,
}

pub(crate) fn int(n: u64) -> String {
    format!("{{\"kind\":\"integer\",\"value\":\"{n}\"}}")
}

fn rat(numerator: &str, denominator: &str) -> String {
    format!(
        "{{\"kind\":\"rational\",\"numerator\":\"{numerator}\",\"denominator\":\"{denominator}\"}}"
    )
}

fn op(kind: &str, left: &str, right: &str) -> String {
    format!("{{\"kind\":\"{kind}\",\"left\":{left},\"right\":{right}}}")
}

/// `value` rounded to the cent.
fn cents(value: &str) -> String {
    let scaled = format!(
        "{{\"kind\":\"round\",\"value\":{}}}",
        op("mul", value, &int(100))
    );
    op("div", &scaled, &int(100))
}

/// A yearly rate in basis points as a monthly rate.
fn monthly(bp: u64) -> String {
    rat(&bp.to_string(), "120000")
}

/// `1 - (1 + rate)^-months`: the annuity's discount term.
fn annuity(rate: &str, months: u64) -> String {
    let grown = format!(
        "{{\"kind\":\"pow\",\"base\":{},\"exponent\":-{months}}}",
        op("add", &int(1), rate)
    );
    op("sub", &int(1), &grown)
}

/// The monthly payment, to the cent: `P r / (1 - (1 + r)^-n)`.
pub(crate) fn payment(loan: &Loan) -> String {
    let r = monthly(loan.rate_bp);
    let lent = op("mul", &int(loan.principal), &r);
    cents(&op("div", &lent, &annuity(&r, loan.months)))
}

/// What one dollar a month for the loan's term is worth today at the cost of funds.
fn factor(months: u64) -> String {
    let c = monthly(COST_OF_FUNDS_BP);
    op("div", &annuity(&c, months), &c)
}

/// The loan's value to the bank, to the cent: the payments discounted at the cost of funds,
/// less the principal.
pub(crate) fn value(loan: &Loan) -> String {
    let present = op("mul", &payment(loan), &factor(loan.months));
    cents(&op("sub", &present, &int(loan.principal)))
}

/// A probability's decimal text (`0.137`) as an exact rational.
pub(crate) fn probability(p: f64) -> Result<String, String> {
    let shown = format!("{p}");
    let (whole, fraction) = shown.split_once('.').unwrap_or((shown.as_str(), ""));
    let in_range = (0.0..=1.0).contains(&p) && fraction.len() <= 32;
    if !in_range
        || !whole
            .chars()
            .chain(fraction.chars())
            .all(|c| c.is_ascii_digit())
    {
        return Err(format!("{shown} is not a probability"));
    }
    let numerator = format!("{whole}{fraction}");
    let denominator = format!("1{}", "0".repeat(fraction.len()));
    let trimmed = numerator.trim_start_matches('0');
    Ok(rat(
        if trimmed.is_empty() { "0" } else { trimmed },
        &denominator,
    ))
}

/// The expected loss: `PD x LGD x P`.
fn expected_loss(loan: &Loan, pd: &str) -> String {
    let loss_share = op("mul", pd, &rat(&loan.lgd_pct.to_string(), "100"));
    op("mul", &loss_share, &int(loan.principal))
}

/// The value less the expected loss, to the cent: `value - PD x LGD x P`.
pub(crate) fn risk_adjusted(loan: &Loan, pd: &str) -> String {
    cents(&op("sub", &value(loan), &expected_loss(loan, pd)))
}

/// An acceptance probability times an amount in cents, to the cent.
pub(crate) fn expected(accept: &str, amount: &str) -> Result<String, String> {
    Ok(cents(&op("mul", accept, &cents_of(amount)?)))
}

/// What a counter-offer must clear: the risk-adjusted value less the capital the loan uses.
/// The offer meets the desk's target when this is not negative.
pub(crate) fn margin(loan: &Loan, pd: &str) -> String {
    op("sub", &risk_adjusted(loan, pd), &capital(loan))
}

/// The monthly payment that meets the target exactly: `(P + EL + capital) / factor`.
pub(crate) fn target_payment(loan: &Loan, pd: &str) -> String {
    let needed = op(
        "add",
        &op("add", &int(loan.principal), &expected_loss(loan, pd)),
        &capital(loan),
    );
    op("div", &needed, &factor(loan.months))
}

/// An amount in cents (`"55000.12"`) as an exact rational.
fn cents_of(amount: &str) -> Result<String, String> {
    let negative = amount.starts_with('-');
    let digits: String = amount.chars().filter(char::is_ascii_digit).collect();
    let sign = if negative { "-" } else { "" };
    let (_, fraction) = amount.split_once('.').unwrap_or((amount, ""));
    (fraction.len() == 2 && !digits.is_empty())
        .then(|| rat(&format!("{sign}{digits}"), "100"))
        .ok_or(format!("{amount} is not an amount in cents"))
}

/// The IRR request for lending the principal and being repaid `payment` every month.
pub(crate) fn irr(loan: &Loan, payment: &str) -> Result<String, String> {
    let monthly_payment = cents_of(payment)?;
    let flows: Vec<String> = core::iter::once(format!(
        "{{\"kind\":\"integer\",\"value\":\"-{}\"}}",
        loan.principal
    ))
    .chain((0..loan.months).map(|_| monthly_payment.clone()))
    .collect();
    Ok(format!(
        "{{\"intent\":\"irr\",\"tolerance\":{IRR_TOLERANCE:e},\"cash_flows\":[{}]}}",
        flows.join(",")
    ))
}

/// A monthly rate as the yearly whole basis point at or above it: `ceil(r x 120000)`.
pub(crate) fn yearly_bp(rate: &str) -> String {
    format!(
        "{{\"kind\":\"ceil\",\"value\":{}}}",
        op("mul", rate, &int(120_000))
    )
}

/// The capital a loan uses, in dollars: `P x RW x 8%`.
pub(crate) fn capital(loan: &Loan) -> String {
    let weight = op("mul", &int(loan.risk_weight_pct), &int(CAPITAL_PCT));
    op(
        "div",
        &op("mul", &int(loan.principal), &weight),
        &int(10_000),
    )
}

/// `limit - (a + b + ...)`: the room left under a limit.
pub(crate) fn room(limit: u64, used: &[String]) -> String {
    let total = used
        .iter()
        .cloned()
        .reduce(|a, b| op("add", &a, &b))
        .unwrap_or_else(|| int(0));
    op("sub", &int(limit), &total)
}

/// A sum of cent amounts given as decimal text.
pub(crate) fn sum_of_cents(amounts: &[String]) -> Result<String, String> {
    let terms = amounts
        .iter()
        .map(|a| cents_of(a))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(terms
        .into_iter()
        .reduce(|a, b| op("add", &a, &b))
        .unwrap_or_else(|| int(0)))
}

/// An exact request for `agent-calc eval`, answered to the cent.
pub(crate) fn exact(expr: &str) -> String {
    format!("{{\"decimal_places\":2,\"expr\":{expr}}}")
}

/// Runs `agent-calc COMMAND` once with `request` on its input.
#[expect(
    clippy::disallowed_methods,
    reason = "the example is the consumer: it owns this process, and the library starts none"
)]
fn spawn(program: &str, command: &str, request: &str) -> Result<Vec<u8>, String> {
    let mut child = Command::new(program)
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    {
        let mut input = child.stdin.take().ok_or("agent-calc has no input")?;
        input
            .write_all(request.as_bytes())
            .map_err(|e| format!("writing to agent-calc: {e}"))?;
    }
    let mut out = Vec::new();
    let stdout = child.stdout.take().ok_or("agent-calc has no output")?;
    let _read = stdout
        .take(MAX_REPLY_BYTES)
        .read_to_end(&mut out)
        .map_err(|e| format!("reading agent-calc: {e}"))?;
    let _status = child.wait().map_err(|e| format!("agent-calc: {e}"))?;
    Ok(out)
}

fn canonical(text: &str) -> Result<Value, String> {
    json::decode(text.as_bytes(), artifact::limits()).map_err(|e| format!("{e:?}"))
}

/// The recorded reply to call `id`, if its request matches `request`.
fn replay(id: &str, request: &Value) -> Result<Value, String> {
    for line in RECORDED.lines().filter(|l| !l.trim().is_empty()) {
        let record = canonical(line)?;
        let r = object(&record).ok_or("a recorded call is not an object")?;
        if text(r, "id") != Some(id) {
            continue;
        }
        let same = r.get("request").map(encoded) == Some(encoded(request));
        if !same {
            return Err(format!(
                "call {id}: the request differs from the recorded one"
            ));
        }
        return r
            .get("reply")
            .cloned()
            .ok_or(format!("call {id}: no recorded reply"));
    }
    Err(format!("call {id}: not in the recording"))
}

impl Calls {
    pub(crate) const fn new(calculator: Calculator) -> Self {
        Self {
            calculator,
            lines: Mutex::new(Vec::new()),
        }
    }

    /// Makes call `id`: `agent-calc COMMAND` with `request`. Returns the reply, refusing one
    /// whose status is not `expect`.
    pub(crate) fn call(
        &self,
        id: &str,
        command: &str,
        request: &str,
        expect: &str,
    ) -> Result<Value, String> {
        let request = canonical(request)?;
        let reply = match &self.calculator {
            Calculator::Live(program) => canonical(&String::from_utf8_lossy(&spawn(
                program,
                command,
                &encoded(&request),
            )?))?,
            Calculator::Recorded => replay(id, &request)?,
        };
        let status = object(&reply)
            .and_then(|r| text(r, "status"))
            .unwrap_or("?");
        if status != expect {
            return Err(format!(
                "call {id}: agent-calc answered {status}, not {expect}"
            ));
        }
        let mut lines = self.lines.lock().map_err(|_| "calc log poisoned")?;
        if lines.len() >= MAX_CALLS {
            return Err(format!("more than {MAX_CALLS} agent-calc calls"));
        }
        lines.push(format!(
            "{{\"id\":{},\"command\":{},\"request\":{},\"reply\":{}}}",
            crate::wire::quoted(id),
            crate::wire::quoted(command),
            encoded(&request),
            encoded(&reply)
        ));
        Ok(reply)
    }

    /// An exact call answered to the cent: the reply's decimal text.
    pub(crate) fn amount(&self, id: &str, expr: &str) -> Result<String, String> {
        let reply = self.call(id, "eval", &exact(expr), "solved")?;
        object(&reply)
            .and_then(|r| text(r, "decimal"))
            .map(str::to_owned)
            .ok_or(format!("call {id}: no decimal in the reply"))
    }

    /// An exact call answered as a whole number.
    pub(crate) fn whole(&self, id: &str, expr: &str) -> Result<u64, String> {
        let request = format!("{{\"decimal_places\":0,\"expr\":{expr}}}");
        let reply = self.call(id, "eval", &request, "solved")?;
        object(&reply)
            .and_then(|r| text(r, "decimal"))
            .and_then(|d| d.parse().ok())
            .ok_or(format!("call {id}: no whole number in the reply"))
    }

    /// The IRR of `request`: agent-calc's approximate monthly rate.
    pub(crate) fn irr(&self, id: &str, request: &str) -> Result<f64, String> {
        let reply = self.call(id, "finance", request, "irr")?;
        match object(&reply).and_then(|r| r.get("approximate_f64")) {
            Some(Value::Number(n)) => Ok(n.value()),
            _ => Err(format!("call {id}: no rate in the reply")),
        }
    }

    /// Every call so far, one per line, for `--save-calc`.
    pub(crate) fn raw(&self) -> Vec<u8> {
        self.lines
            .lock()
            .map(|l| {
                l.iter()
                    .map(|x| format!("{x}\n"))
                    .collect::<String>()
                    .into_bytes()
            })
            .unwrap_or_default()
    }

    /// How many calls were made.
    pub(crate) fn count(&self) -> usize {
        self.lines.lock().map(|l| l.len()).unwrap_or(0)
    }
}
