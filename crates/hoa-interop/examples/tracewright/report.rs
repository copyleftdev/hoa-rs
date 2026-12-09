//! The review's sections for the scribe, the run as text for a terminal, and as JSON for the
//! site's replay.

use core::fmt::Write as _;

use crate::desk::{INCIDENT, Review, severity};
use crate::wire::quoted;

fn timeline(review: &Review) -> String {
    let mut lines: Vec<(String, String)> = review
        .evidence
        .chains
        .iter()
        .flat_map(|c| {
            [
                (
                    c.trigger_time.clone(),
                    format!("{}: `{}`", c.entity, c.trigger),
                ),
                (
                    c.response_time.clone(),
                    format!("{} fails: `{}`", c.entity, c.response),
                ),
            ]
        })
        .collect();
    lines.sort();
    let mut out = String::new();
    for (time, line) in lines {
        let _w = writeln!(out, "- {} {line}", time.get(11..19).unwrap_or(&time));
    }
    out.trim_end().to_owned()
}

fn verdicts(review: &Review) -> String {
    let mut out = String::new();
    for (c, v) in review.evidence.chains.iter().zip(&review.analysis.chains) {
        let _w = writeln!(
            out,
            "- {}: {} ({:.2}), root-cause likelihood {:.2}",
            c.entity,
            v.role.replace('_', " "),
            v.role_confidence,
            v.root
        );
    }
    out.trim_end().to_owned()
}

/// The review, section by section, as the scribe writes it.
pub(crate) fn sections(review: &Review) -> Vec<(String, String)> {
    let e = &review.evidence;
    let root = review.root.and_then(|n| e.chains.get(n));
    let cause = root.map_or_else(
        || "Undetermined: no single chain qualified, so the on-call lead decides.".to_owned(),
        |c| {
            format!(
                "{}: `{}` at {}, then `{}`.",
                c.entity, c.trigger, c.trigger_time, c.response
            )
        },
    );
    let shifts: Vec<String> = e
        .shifts
        .iter()
        .take(3)
        .map(|s| format!("`{}` {:.2}", s.path, s.effect))
        .collect();
    vec![
        (
            format!("{INCIDENT}: checkout failures"),
            format!(
                "{}. Kind: {} ({:.2}). Root cause: {cause}",
                severity(&review.analysis),
                review.analysis.kind.replace('_', " "),
                review.analysis.kind_confidence
            ),
        ),
        ("Timeline".into(), timeline(review)),
        ("Each chain".into(), verdicts(review)),
        (
            "Evidence".into(),
            format!(
                "{} over {} events. Drift {}: fields new in the incident window: {}. Largest shifts: {}.",
                e.server,
                e.events,
                e.severity.to_lowercase(),
                e.added.join(", "),
                shifts.join(", ")
            ),
        ),
        ("Remediation".into(), format!("{}.", review.remediation)),
        (
            "How this was found".into(),
            "vajra found the chains and the drift through two MCP tool calls. Jev answered typed \
             questions about each chain in one request. The desk's rule named the root cause: the one \
             chain Jev calls a root cause and gives more than 0.5."
                .into(),
        ),
    ]
}

/// The run as text for a terminal.
pub(crate) fn report(mode: &str, review: &Review) -> String {
    let mut out = format!(
        "Tracewright: {INCIDENT}, {mode} run. A made-up outage; the logs, services and people are fictional.\n\
         tools: {} (MCP over stdio), {} chains, tracer task {}\n\
         analyst: {} typed questions in one Jev request ({}), answered by {}, usage {}\n\
         scribe stream: {}\n\n",
        review.evidence.server,
        review.evidence.chains.len(),
        review.trace_state,
        review.evidence.chains.len() * 2 + 2,
        review.requested,
        review.model,
        review.usage,
        review.states.join(" > ")
    );
    out.push_str(&review.document);
    out
}

fn chain_json(review: &Review, n: usize) -> Option<String> {
    let c = review.evidence.chains.get(n)?;
    let v = review.analysis.chains.get(n)?;
    Some(format!(
        "{{\"entity\":{},\"trigger\":{},\"trigger_time\":{},\"response\":{},\"response_time\":{},\
         \"role\":{},\"role_confidence\":{},\"root\":{},\"named_root\":{}}}",
        quoted(&c.entity),
        quoted(&c.trigger),
        quoted(&c.trigger_time),
        quoted(&c.response),
        quoted(&c.response_time),
        quoted(&v.role),
        v.role_confidence,
        v.root,
        review.root == Some(n)
    ))
}

/// The run as JSON: the site's replay is drawn from this.
pub(crate) fn transcript(mode: &str, review: &Review) -> String {
    let e = &review.evidence;
    let chains: Vec<String> = (0..e.chains.len())
        .filter_map(|n| chain_json(review, n))
        .collect();
    let shifts: Vec<String> = e
        .shifts
        .iter()
        .map(|s| format!("{{\"path\":{},\"effect\":{}}}", quoted(&s.path), s.effect))
        .collect();
    let added: Vec<String> = e.added.iter().map(|a| quoted(a)).collect();
    let states: Vec<String> = review.states.iter().map(|s| quoted(s)).collect();
    format!(
        "{{\"schema\":\"tracewright/transcript/1\",\"run\":{},\"incident\":{},\"tools\":{},\"events\":{},\
         \"requested\":{},\"model\":{},\"usage\":{},\"chains\":[{}],\"drift\":{{\"severity\":{},\"added\":[{}],\
         \"shifts\":[{}]}},\"changes\":[{}],\"kind\":{},\"kind_confidence\":{},\"severity\":{},\
         \"remediation\":{},\"scribe\":[{}],\"document\":{}}}\n",
        quoted(mode),
        quoted(INCIDENT),
        quoted(&e.server),
        e.events,
        quoted(&review.requested),
        quoted(&review.model),
        review.usage,
        chains.join(","),
        quoted(&e.severity),
        added.join(","),
        shifts.join(","),
        e.changes.join(","),
        quoted(&review.analysis.kind),
        review.analysis.kind_confidence,
        quoted(severity(&review.analysis)),
        quoted(&review.remediation),
        states.join(","),
        quoted(&review.document)
    )
}
