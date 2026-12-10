//! The minutes' sections for the scribe, the run as text for a terminal, and as JSON for the
//! site's replay.

use core::fmt::Write as _;

use crate::book::{
    CAPITAL, CAPITAL_PCT, COST_OF_FUNDS_BP, FUNDING, PROPERTY, ROUND, dollars, money,
};
use crate::desk::{OFFICER, OFFICER_NOTE, Round, held};
use crate::wire::quoted;

fn decision(round: &Round, n: usize) -> &'static str {
    match (round.outcomes.get(n), round.verdicts.get(n)) {
        (Some(o), _) if o.fund => "funded",
        (_, Some(v)) if held(v) => "held for a credit officer",
        _ => "not funded",
    }
}

fn lines(round: &Round) -> String {
    let mut out = String::new();
    let rows = round
        .priced
        .iter()
        .zip(&round.verdicts)
        .zip(&round.outcomes);
    for (n, ((p, v), o)) in rows.enumerate() {
        let l = &p.loan;
        let _w = writeln!(
            out,
            "- **{} {}** ({}), {} over {} months: payment {}, value {}. Jev: default {:.2}, main risk {} \
             ({:.2}), red flag {:.2}. Risk-adjusted {}: **{}**.",
            l.id,
            l.borrower,
            l.sector,
            dollars(l.principal),
            l.months,
            money(&p.payment),
            money(&p.value),
            v.default,
            v.risk.replace('_', " "),
            v.risk_confidence,
            v.flag,
            money(&o.risk_adjusted),
            decision(round, n)
        );
    }
    out.trim_end().to_owned()
}

fn holds(round: &Round) -> String {
    let held: Vec<String> = round
        .priced
        .iter()
        .zip(&round.outcomes)
        .filter(|(_, o)| !o.hold.is_empty())
        .map(|(p, o)| {
            format!(
                "- {} {}: {}",
                p.loan.id,
                p.loan.borrower,
                o.hold.join(" > ")
            )
        })
        .collect();
    if held.is_empty() {
        return "None: Jev found no red flag above 0.5.".into();
    }
    format!("{}\n\n{OFFICER}: \"{OFFICER_NOTE}.\"", held.join("\n"))
}

fn funded(round: &Round) -> (usize, u64) {
    round
        .priced
        .iter()
        .zip(&round.outcomes)
        .filter(|(_, o)| o.fund)
        .fold((0, 0), |(n, sum), (p, _)| {
            (n + 1, sum.saturating_add(p.loan.principal))
        })
}

/// The minutes, section by section, as the scribe writes them.
pub(crate) fn sections(round: &Round) -> Vec<(String, String)> {
    let (count, lent) = funded(round);
    let [funding, capital, property] = &round.room;
    vec![
        (
            format!("{ROUND}: funding decision"),
            format!(
                "Funded {count} of {} applications, {} in all. Risk-adjusted value of the book: {}. \
                 Room left: {} of funding, {} of capital, {} of property lending.",
                round.priced.len(),
                dollars(lent),
                money(&round.book_value),
                money(funding),
                money(capital),
                money(property)
            ),
        ),
        ("Each application".into(), lines(round)),
        ("Held for a credit officer".into(), holds(round)),
        (
            "Limits".into(),
            format!(
                "Funding {}. Capital {} ({CAPITAL_PCT}% of each loan's risk-weighted amount). Commercial \
                 real estate and hotels together {}. Cost of funds {}.{:02}%.",
                dollars(FUNDING),
                dollars(CAPITAL),
                dollars(PROPERTY),
                COST_OF_FUNDS_BP / 100,
                COST_OF_FUNDS_BP % 100
            ),
        ),
        (
            "How this was decided".into(),
            format!(
                "agent-calc worked out every dollar figure exactly, rounded to the cent, in {} calls. Jev \
                 read the memos and answered three typed questions about each loan in one request. A loan \
                 with a red flag above 0.5 went to a credit officer. Risk-adjusted value is the value less \
                 Jev's default probability times the loss if it defaults. A binary linear program in \
                 agent-calc chose the loans, and the desk checked each limit exactly before signing.",
                round.calls
            ),
        ),
    ]
}

/// The run as text for a terminal.
pub(crate) fn report(mode: &str, round: &Round) -> String {
    let mut out = format!(
        "Strongroom: {ROUND}, {mode} run. A made-up bank; the borrowers, memos and people are fictional.\n\
         intake task {}; quant: {} agent-calc calls\n\
         analyst: {} typed questions in one Jev request ({}), answered by {}, usage {}\n\
         scribe stream: {}\n\n",
        round.intake,
        round.calls,
        round.priced.len() * 3,
        round.requested,
        round.model,
        round.usage,
        round.states.join(" > ")
    );
    out.push_str(&round.document);
    out
}

fn loan_json(round: &Round, n: usize) -> Option<String> {
    let p = round.priced.get(n)?;
    let v = round.verdicts.get(n)?;
    let o = round.outcomes.get(n)?;
    let l = &p.loan;
    let hold: Vec<String> = o.hold.iter().map(|s| quoted(s)).collect();
    Some(format!(
        "{{\"id\":{},\"borrower\":{},\"sector\":{},\"principal\":{},\"rate_bp\":{},\"months\":{},\
         \"lgd_pct\":{},\"risk_weight_pct\":{},\"payment\":{},\"value\":{},\"default\":{},\"risk\":{},\
         \"risk_confidence\":{},\"flag\":{},\"risk_adjusted\":{},\"fund\":{},\"hold\":[{}],\"decision\":{}}}",
        quoted(&l.id),
        quoted(&l.borrower),
        quoted(&l.sector),
        l.principal,
        l.rate_bp,
        l.months,
        l.lgd_pct,
        l.risk_weight_pct,
        quoted(&p.payment),
        quoted(&p.value),
        v.default,
        quoted(&v.risk),
        v.risk_confidence,
        v.flag,
        quoted(&o.risk_adjusted),
        o.fund,
        hold.join(","),
        quoted(decision(round, n))
    ))
}

/// The run as JSON: the site's replay is drawn from this.
pub(crate) fn transcript(mode: &str, round: &Round) -> String {
    let loans: Vec<String> = (0..round.priced.len())
        .filter_map(|n| loan_json(round, n))
        .collect();
    let states: Vec<String> = round.states.iter().map(|s| quoted(s)).collect();
    let [funding, capital, property] = &round.room;
    format!(
        "{{\"schema\":\"strongroom/transcript/1\",\"run\":{},\"round\":{},\"requested\":{},\"model\":{},\
         \"usage\":{},\"calls\":{},\"limits\":{{\"funding\":{FUNDING},\"capital\":{CAPITAL},\"property\":{PROPERTY},\
         \"cost_of_funds_bp\":{COST_OF_FUNDS_BP}}},\"loans\":[{}],\"room\":{{\"funding\":{},\"capital\":{},\
         \"property\":{}}},\"book_value\":{},\"scribe\":[{}],\"document\":{}}}\n",
        quoted(mode),
        quoted(ROUND),
        quoted(&round.requested),
        quoted(&round.model),
        round.usage,
        round.calls,
        loans.join(","),
        quoted(funding),
        quoted(capital),
        quoted(property),
        quoted(&round.book_value),
        states.join(","),
        quoted(&round.document)
    )
}
