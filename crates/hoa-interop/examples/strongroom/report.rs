//! The minutes' sections for the scribe, the run as text for a terminal, and as JSON for the
//! site's replay.

use core::fmt::Write as _;

use crate::book::{
    CAPITAL, CAPITAL_PCT, COST_OF_FUNDS_BP, FUNDING, PROPERTY, ROUND, dollars, money, percent,
};
use crate::desk::{Fate, JevRun, OFFICER, OFFICER_NOTE, Round, held};
use crate::quant::positive;
use crate::wire::quoted;

fn decision(round: &Round, n: usize) -> &'static str {
    match (round.outcomes.get(n), round.verdicts.get(n)) {
        (Some(o), _) if o.fund && o.offer.is_some() => "counter-offer made",
        (Some(o), _) if o.fund => "funded",
        (_, Some(v)) if held(v) => "held for a credit officer",
        (Some(o), _) if o.offer.is_some() && positive(&o.value) => {
            "counter-offered, left out by the limits"
        }
        (Some(o), _) if o.offer.is_some() => "counter-offered, not worth funding",
        (Some(o), _) if positive(&o.value) => "left out by the limits",
        _ => "not funded",
    }
}

/// One counter-offer as a sentence, if the loan got one.
fn offer_line(o: &Fate) -> String {
    match (&o.offer, &o.reply, &o.at_offer) {
        (Some(offer), Some(reply), Some(at_offer)) => format!(
            " Counter-offer {} (payment {}). Jev: accepts {:.2}, default at the offer {:.2}; \
             risk-adjusted at the offer {}, expected {}.",
            percent(offer.rate_bp),
            money(&offer.payment),
            reply.accept,
            reply.default,
            money(at_offer),
            money(&o.value)
        ),
        _ => String::new(),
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
            "- **{} {}** ({}), {} at {} over {} months: payment {}, value {}. Jev: default {:.2}, main \
             risk {} ({:.2}), red flag {:.2}. Risk-adjusted {}.{} **{}**.",
            l.id,
            l.borrower,
            l.sector,
            dollars(l.principal),
            percent(l.rate_bp),
            l.months,
            money(&p.payment),
            money(&p.value),
            v.default,
            v.risk.replace('_', " "),
            v.risk_confidence,
            v.flag,
            money(&o.risk_adjusted),
            offer_line(o),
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

fn counters(round: &Round) -> String {
    let offered: Vec<String> = round
        .priced
        .iter()
        .zip(&round.outcomes)
        .filter_map(|(p, o)| {
            let offer = o.offer.as_ref()?;
            Some(format!(
                "- {} {}: asked {}, offered {}; at the offer the risk-adjusted value clears its capital \
                 by {}.",
                p.loan.id,
                p.loan.borrower,
                percent(p.loan.rate_bp),
                percent(offer.rate_bp),
                money(&offer.margin)
            ))
        })
        .collect();
    if offered.is_empty() {
        return "None: every loan not held was worth more than its expected loss.".into();
    }
    offered.join("\n")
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
    let countered = round
        .outcomes
        .iter()
        .filter(|o| o.fund && o.offer.is_some())
        .count();
    let [funding, capital, property] = &round.room;
    vec![
        (
            format!("{ROUND}: funding decision"),
            format!(
                "Committed {} to {count} of {} applications: {} at the rate asked, {} as counter-offers \
                 the borrower may still decline. Expected value of the book: {}. Room left: {} of \
                 funding, {} of capital, {} of property lending.",
                dollars(lent),
                round.priced.len(),
                count - countered,
                countered,
                money(&round.book_value),
                money(funding),
                money(capital),
                money(property)
            ),
        ),
        ("Each application".into(), lines(round)),
        ("Counter-offers".into(), counters(round)),
        ("Held for a credit officer".into(), holds(round)),
        (
            "Limits".into(),
            format!(
                "Funding {}. Capital {} ({CAPITAL_PCT}% of each loan's risk-weighted amount). Commercial \
                 real estate and hotels together {}. Cost of funds {}. A counter-offer is priced at the \
                 lowest whole basis point at which the risk-adjusted value covers the capital the loan \
                 uses.",
                dollars(FUNDING),
                dollars(CAPITAL),
                dollars(PROPERTY),
                percent(COST_OF_FUNDS_BP)
            ),
        ),
        (
            "How this was decided".into(),
            format!(
                "agent-calc worked out every dollar figure exactly, rounded to the cent, in {} calls. Jev \
                 read the memos and answered three typed questions about each loan in one request. A loan \
                 with a red flag above 0.5 went to a credit officer. Risk-adjusted value is the value less \
                 Jev's default probability times the loss if it defaults. A loan worth no more than its \
                 expected loss got a counter-offer: agent-calc found the rate from an IRR and proved it \
                 exactly, and a second Jev request asked whether each borrower would accept and how \
                 likely they were to default at the new payment. A counter-offer's expected value is \
                 the acceptance probability times its risk-adjusted value. A binary linear program in \
                 agent-calc chose the loans with the most expected value, and the desk checked each \
                 limit exactly before signing.",
                round.calls
            ),
        ),
    ]
}

fn jev_line(name: &str, run: &JevRun) -> String {
    format!(
        "{name}: {} typed questions in one Jev request ({}), answered by {}, usage {}\n",
        run.questions, run.requested, run.model, run.usage
    )
}

fn jev_json(run: &JevRun) -> String {
    format!(
        "{{\"questions\":{},\"requested\":{},\"model\":{},\"usage\":{}}}",
        run.questions,
        quoted(&run.requested),
        quoted(&run.model),
        run.usage
    )
}

fn offer_json(o: &Fate) -> String {
    match (&o.offer, &o.reply, &o.at_offer) {
        (Some(offer), Some(reply), Some(at_offer)) => format!(
            "{{\"rate_bp\":{},\"payment\":{},\"margin\":{},\"accept\":{},\"default\":{},\"at_offer\":{}}}",
            offer.rate_bp,
            quoted(&offer.payment),
            quoted(&offer.margin),
            reply.accept,
            reply.default,
            quoted(at_offer)
        ),
        _ => "null".into(),
    }
}

/// The run as text for a terminal.
pub(crate) fn report(mode: &str, round: &Round) -> String {
    let mut out = format!(
        "Strongroom: {ROUND}, {mode} run. A made-up bank; the borrowers, memos and people are fictional.\n\
         intake task {}; quant: {} agent-calc calls\n\
         {}{}\
         scribe stream: {}\n\n",
        round.intake,
        round.calls,
        jev_line("analyst", &round.analysis),
        round
            .offers
            .as_ref()
            .map_or(String::new(), |r| jev_line("offers", r)),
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
         \"risk_confidence\":{},\"flag\":{},\"risk_adjusted\":{},\"offer\":{},\"expected\":{},\"fund\":{},\
         \"hold\":[{}],\"decision\":{}}}",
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
        offer_json(o),
        quoted(&o.value),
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
        "{{\"schema\":\"strongroom/transcript/2\",\"run\":{},\"round\":{},\"analysis\":{},\"offers\":{},\
         \"calls\":{},\"limits\":{{\"funding\":{FUNDING},\"capital\":{CAPITAL},\"property\":{PROPERTY},\
         \"cost_of_funds_bp\":{COST_OF_FUNDS_BP}}},\"loans\":[{}],\"room\":{{\"funding\":{},\"capital\":{},\
         \"property\":{}}},\"book_value\":{},\"scribe\":[{}],\"document\":{}}}\n",
        quoted(mode),
        quoted(ROUND),
        jev_json(&round.analysis),
        round.offers.as_ref().map_or("null".into(), jev_json),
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
