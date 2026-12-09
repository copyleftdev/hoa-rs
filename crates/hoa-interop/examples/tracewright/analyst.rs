//! The analyst: one Jev request with typed questions about every chain vajra found, and about
//! the incident as a whole. Jev weighs the evidence; the desk's rules decide what to do with it.

use hoa_jev_types::{Answer as Typed, Response};

use crate::evidence::Evidence;
use crate::wire::quoted;

/// What part a chain played.
pub(crate) const ROLES: [(&str, &str); 3] = [
    (
        "root_cause",
        "it started the incident: nothing upstream of it failed first",
    ),
    (
        "propagated",
        "it failed because something it depends on failed",
    ),
    (
        "unrelated",
        "it failed at the same time but nothing on the failing path depends on it",
    ),
];

/// What kind of cause it was.
pub(crate) const KINDS: [(&str, &str); 5] = [
    ("config_change", "a configuration change"),
    ("capacity", "load beyond capacity with nothing changed"),
    (
        "dependency_failure",
        "a third-party or external dependency failed",
    ),
    ("code_defect", "a code release introduced a bug"),
    ("infrastructure", "hardware, disk, network or host failure"),
];

/// Severity, lowest first.
pub(crate) const SEVERITY: [&str; 4] = [
    "SEV4: no customer impact",
    "SEV3: minor degradation",
    "SEV2: a major feature failing for many customers",
    "SEV1: the whole service down",
];

fn criteria(items: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = items
        .iter()
        .map(|(k, t)| format!("{}:{}", quoted(k), quoted(t)))
        .collect();
    pairs.join(",")
}

fn chain_questions(n: usize, entity: &str) -> String {
    format!(
        "\"c{n}_role\":{{\"type\":\"choice\",\"instructions\":{},\"criteria\":{{{}}}}},\
         \"c{n}_root\":{{\"type\":\"noul\",\"instructions\":{}}}",
        quoted(&format!(
            "C{n} ({entity}): what part did this chain play in the incident?"
        )),
        criteria(&ROLES),
        quoted(&format!(
            "C{n} ({entity}): is this chain's trigger the root cause of the customer-facing failures?"
        )),
    )
}

/// One Jev request: two questions per chain and two about the incident.
pub(crate) fn request(evidence: &Evidence) -> Vec<u8> {
    let mut questions: Vec<String> = evidence
        .chains
        .iter()
        .enumerate()
        .map(|(n, c)| chain_questions(n, &c.entity))
        .collect();
    let severity: Vec<String> = SEVERITY.iter().map(|s| quoted(s)).collect();
    questions.push(format!(
        "\"kind\":{{\"type\":\"choice\",\"instructions\":{},\"criteria\":{{{}}}}},\
         \"severity\":{{\"type\":\"score\",\"instructions\":{},\"criteria\":[{}]}}",
        quoted("What kind of cause started this incident?"),
        criteria(&KINDS),
        quoted("How severe was the incident for customers?"),
        severity.join(",")
    ));
    format!(
        "{{\"model\":\"jev-latest\",\"state\":{},\"questions\":{{{}}}}}",
        quoted(&evidence.state()),
        questions.join(",")
    )
    .into_bytes()
}

/// Jev's two answers about one chain.
#[derive(Debug, Clone)]
pub(crate) struct Verdict {
    pub(crate) role: String,
    pub(crate) role_confidence: f64,
    pub(crate) root: f64,
}

/// Jev's answers about the incident.
#[derive(Debug, Clone)]
pub(crate) struct Analysis {
    pub(crate) chains: Vec<Verdict>,
    pub(crate) kind: String,
    pub(crate) kind_confidence: f64,
    pub(crate) severity: usize,
}

fn find<'a>(response: &'a Response, name: &str) -> Result<&'a Typed, String> {
    response
        .answers()
        .find(|(id, _)| id.as_str() == name)
        .map(|(_, a)| a)
        .ok_or(format!("Jev left out {name}"))
}

fn choice(
    response: &Response,
    name: &str,
    allowed: &[(&str, &str)],
) -> Result<(String, f64), String> {
    let Typed::Choice {
        choice, confidence, ..
    } = find(response, name)?
    else {
        return Err(format!("{name} is not a Choice"));
    };
    if !allowed.iter().any(|(k, _)| *k == &**choice) {
        return Err(format!("{name} chose {choice}, not on the list"));
    }
    Ok((choice.to_string(), confidence.get()))
}

/// Reads Jev's answers into the analysis, refusing any answer of the wrong type.
pub(crate) fn analysis(response: &Response, chains: usize) -> Result<Analysis, String> {
    let mut verdicts = Vec::new();
    for n in 0..chains {
        let (role, role_confidence) = choice(response, &format!("c{n}_role"), &ROLES)?;
        let Typed::Noul { noul } = find(response, &format!("c{n}_root"))? else {
            return Err(format!("c{n}_root is not a Noul"));
        };
        verdicts.push(Verdict {
            role,
            role_confidence,
            root: noul.get(),
        });
    }
    let (kind, kind_confidence) = choice(response, "kind", &KINDS)?;
    let Typed::Score { probabilities, .. } = find(response, "severity")? else {
        return Err("severity is not a Score".into());
    };
    let severity = probabilities
        .iter()
        .max_by(|a, b| a.1.get().total_cmp(&b.1.get()))
        .and_then(|(key, _)| key.parse().ok())
        .filter(|&i: &usize| i < SEVERITY.len())
        .ok_or("severity has no likeliest level")?;
    Ok(Analysis {
        chains: verdicts,
        kind,
        kind_confidence,
        severity,
    })
}
