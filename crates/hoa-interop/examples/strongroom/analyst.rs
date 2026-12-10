//! The credit analyst: one Jev request with three typed questions about every application. Jev
//! reads the memos; agent-calc does the money; the desk's rules decide.

use hoa_jev_types::{Answer as Typed, Response};

use crate::book::{Loan, dollars, money, percent};
use crate::wire::quoted;

/// The main risk in a loan.
pub(crate) const RISKS: [(&str, &str); 5] = [
    (
        "cash_flow",
        "falling or uneven cash flow to cover the payments",
    ),
    (
        "concentration",
        "the business depends on one customer, tenant or contract",
    ),
    ("collateral", "the collateral may not cover the loan"),
    ("sector", "trouble across the borrower's industry or market"),
    (
        "governance",
        "management, disclosure or record-keeping concerns",
    ),
];

/// What the analyst knows about a loan beyond its application: agent-calc's figures.
#[derive(Debug, Clone)]
pub(crate) struct Priced {
    pub(crate) loan: Loan,
    /// The monthly payment, to the cent.
    pub(crate) payment: String,
    /// The value to the bank at the cost of funds, to the cent.
    pub(crate) value: String,
}

fn criteria(items: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = items
        .iter()
        .map(|(k, t)| format!("{}:{}", quoted(k), quoted(t)))
        .collect();
    pairs.join(",")
}

fn loan_questions(n: usize, loan: &Loan) -> String {
    let who = format!("{} ({})", loan.id, loan.borrower);
    format!(
        "\"l{n}_default\":{{\"type\":\"noul\",\"instructions\":{}}},\
         \"l{n}_risk\":{{\"type\":\"choice\",\"instructions\":{},\"criteria\":{{{}}}}},\
         \"l{n}_flag\":{{\"type\":\"noul\",\"instructions\":{}}}",
        quoted(&format!(
            "{who}: will this borrower fall more than 90 days behind on a payment before the loan is repaid?"
        )),
        quoted(&format!("{who}: what is the main risk in this loan?")),
        criteria(&RISKS),
        quoted(&format!(
            "{who}: does the memo show signs of misrepresentation that a credit officer must clear \
             before funding, such as figures that disagree with each other or an undisclosed related \
             party? Business weakness on its own is not a red flag."
        )),
    )
}

/// The applications and agent-calc's figures, as the analyst's Jev state.
pub(crate) fn state(priced: &[Priced]) -> String {
    let mut out = String::from(
        "Commercial loan applications at a made-up bank, funding round 2027-Q1. Each loan is repaid in \
         equal monthly payments. Payment and value come from an exact calculator; value is the \
         payments discounted at the bank's 4.50% cost of funds, less the amount lent.\n",
    );
    for p in priced {
        let l = &p.loan;
        out.push_str(&format!(
            "\n{} {} ({}): {} at {}.{:02}% over {} months; payment ${} a month; value ${}. \
             Loss if it defaults: {}% of the amount. Memo: {}\n",
            l.id,
            l.borrower,
            l.sector,
            dollars(l.principal),
            l.rate_bp / 100,
            l.rate_bp % 100,
            l.months,
            p.payment,
            p.value,
            l.lgd_pct,
            l.memo
        ));
    }
    out
}

/// One Jev request: three questions per application.
pub(crate) fn request(priced: &[Priced]) -> Vec<u8> {
    let questions: Vec<String> = priced
        .iter()
        .enumerate()
        .map(|(n, p)| loan_questions(n, &p.loan))
        .collect();
    format!(
        "{{\"model\":\"jev-latest\",\"state\":{},\"questions\":{{{}}}}}",
        quoted(&state(priced)),
        questions.join(",")
    )
    .into_bytes()
}

/// A counter-offer the quant priced: the rate, agent-calc's payment at it, and how far the
/// risk-adjusted value clears the capital the loan uses.
#[derive(Debug, Clone)]
pub(crate) struct Offer {
    pub(crate) rate_bp: u64,
    pub(crate) payment: String,
    pub(crate) margin: String,
}

fn offer_questions(n: usize, p: &Priced, offer: &Offer) -> String {
    let l = &p.loan;
    let who = format!("{} ({})", l.id, l.borrower);
    let terms = format!(
        "the bank declines the loan at the {} the borrower asked for and offers {} instead: a payment \
         of {} a month instead of {}",
        percent(l.rate_bp),
        percent(offer.rate_bp),
        money(&offer.payment),
        money(&p.payment)
    );
    format!(
        "\"o{n}_accept\":{{\"type\":\"noul\",\"instructions\":{}}},\
         \"o{n}_default\":{{\"type\":\"noul\",\"instructions\":{}}}",
        quoted(&format!(
            "{who}: {terms}. Will the borrower accept the counter-offer?"
        )),
        quoted(&format!(
            "{who}: if the borrower accepts the counter-offer at {}, will they fall more than 90 days \
             behind on a payment before the loan is repaid?",
            percent(offer.rate_bp)
        )),
    )
}

/// The second Jev request: two questions about each counter-offer, with the same state.
pub(crate) fn offers_request(priced: &[Priced], offers: &[Option<Offer>]) -> Vec<u8> {
    let questions: Vec<String> = priced
        .iter()
        .zip(offers)
        .enumerate()
        .filter_map(|(n, (p, o))| o.as_ref().map(|o| offer_questions(n, p, o)))
        .collect();
    format!(
        "{{\"model\":\"jev-latest\",\"state\":{},\"questions\":{{{}}}}}",
        quoted(&state(priced)),
        questions.join(",")
    )
    .into_bytes()
}

/// Jev's two answers about one counter-offer.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    /// The probability the borrower accepts the offer.
    pub(crate) accept: f64,
    /// The probability of a 90-day default at the offered payment.
    pub(crate) default: f64,
}

/// Reads Jev's answers about the counter-offers, one per offered loan.
pub(crate) fn replies(
    response: &Response,
    offers: &[Option<Offer>],
) -> Result<Vec<Option<Reply>>, String> {
    offers
        .iter()
        .enumerate()
        .map(|(n, o)| {
            o.as_ref()
                .map(|_| {
                    Ok(Reply {
                        accept: noul(response, &format!("o{n}_accept"))?,
                        default: noul(response, &format!("o{n}_default"))?,
                    })
                })
                .transpose()
        })
        .collect()
}

/// Jev's three answers about one application.
#[derive(Debug, Clone)]
pub(crate) struct Verdict {
    /// The probability of a 90-day default before the loan is repaid.
    pub(crate) default: f64,
    pub(crate) risk: String,
    pub(crate) risk_confidence: f64,
    /// The probability the memo holds a red flag for a credit officer.
    pub(crate) flag: f64,
}

fn find<'a>(response: &'a Response, name: &str) -> Result<&'a Typed, String> {
    response
        .answers()
        .find(|(id, _)| id.as_str() == name)
        .map(|(_, a)| a)
        .ok_or(format!("Jev left out {name}"))
}

fn noul(response: &Response, name: &str) -> Result<f64, String> {
    match find(response, name)? {
        Typed::Noul { noul } => Ok(noul.get()),
        _ => Err(format!("{name} is not a Noul")),
    }
}

/// Reads Jev's answers, refusing any answer of the wrong type or off the list.
pub(crate) fn verdicts(response: &Response, loans: usize) -> Result<Vec<Verdict>, String> {
    let mut out = Vec::new();
    for n in 0..loans {
        let name = format!("l{n}_risk");
        let Typed::Choice {
            choice, confidence, ..
        } = find(response, &name)?
        else {
            return Err(format!("{name} is not a Choice"));
        };
        if !RISKS.iter().any(|(k, _)| *k == &**choice) {
            return Err(format!("{name} chose {choice}, not on the list"));
        }
        out.push(Verdict {
            default: noul(response, &format!("l{n}_default"))?,
            risk: choice.to_string(),
            risk_confidence: confidence.get(),
            flag: noul(response, &format!("l{n}_flag"))?,
        });
    }
    Ok(out)
}
