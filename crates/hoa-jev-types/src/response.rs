//! Responses (RFC-0006, HOA-010, HOA-013..HOA-016). Every number is kept exactly as decoded.

use hoa_core::json::{self, Object, Value};
use hoa_core::{Confidence, ModelId, Probability, QuestionId, ResourceLimits};

use crate::refusal::{Code, Refusal, ResponseRefusal};
use crate::request::{Question, Request};
use crate::shape::{confidence, keys_equal, number, object, probability, string};

/// The four edges of a Box answer, each a fraction of the image in [0, 1].
#[cfg(feature = "experimental-box")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxEdges {
    /// Top edge.
    pub top: f64,
    /// Bottom edge.
    pub bottom: f64,
    /// Left edge.
    pub left: f64,
    /// Right edge.
    pub right: f64,
}

/// One answer, by kind, with its native payload. Nothing reduces an answer to one number
/// (HOA-009). Distributions keep their keys and wire order and are never normalized (HOA-015).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Answer {
    /// The probability that the answer is yes.
    Noul {
        /// As received.
        noul: Probability,
    },
    /// The chosen criterion, a probability per criterion, and Jev's confidence.
    Choice {
        /// The chosen criterion's name.
        choice: Box<str>,
        /// Per criterion, in wire order.
        probabilities: Vec<(Box<str>, Probability)>,
        /// Confidence in the whole answer.
        confidence: Confidence,
    },
    /// The score, a probability per level, the legend, and Jev's confidence.
    Score {
        /// As received.
        score: f64,
        /// Per level "0" to "n-1", in wire order.
        probabilities: Vec<(Box<str>, Probability)>,
        /// The legend, as received.
        legend: Object,
        /// Confidence in the whole answer.
        confidence: Confidence,
    },
    /// A region and an optional confidence.
    #[cfg(feature = "experimental-box")]
    Box {
        /// The region.
        edges: BoxEdges,
        /// Absent or null on the wire is `None`.
        confidence: Option<Confidence>,
    },
}

/// A validated response, beside the request it answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    requested: ModelId,
    model: ModelId,
    usage: Object,
    answers: Vec<(QuestionId, Answer)>,
    raw: Box<[u8]>,
}

impl Response {
    /// The selector the request named, such as `jev-latest`.
    #[must_use]
    pub const fn requested(&self) -> &ModelId {
        &self.requested
    }

    /// The model version that answered, exactly as received (HOA-016).
    #[must_use]
    pub const fn model(&self) -> &ModelId {
        &self.model
    }

    /// `usage`, exactly as received.
    #[must_use]
    pub const fn usage(&self) -> &Object {
        &self.usage
    }

    /// Answers in wire order.
    pub fn answers(&self) -> impl Iterator<Item = (&QuestionId, &Answer)> {
        self.answers.iter().map(|(id, a)| (id, a))
    }

    /// The response bytes exactly as received.
    #[must_use]
    pub const fn raw(&self) -> &[u8] {
        &self.raw
    }
}

/// Validate response bytes against their request, as `tools/ref/jev.py` `validate_response`.
///
/// # Errors
/// The first refusal in the reference's order, with the raw bytes handed back.
pub fn validate_response(
    request: &Request,
    raw: Vec<u8>,
    max_bytes: usize,
) -> Result<Response, ResponseRefusal> {
    let limits = ResourceLimits {
        max_bytes,
        ..ResourceLimits::JEV_REQUEST
    };
    let document = match json::decode(&raw, limits) {
        Ok(Value::Object(document)) => document,
        Ok(_) => {
            let refusal = Refusal::new(Code::ResponseNotObject, "response");
            return Err(refused(refusal, None, raw));
        }
        Err(e) => return Err(refused(Refusal::from(e), None, raw)),
    };
    match decoded(request, &document) {
        Ok((model, usage, answers)) => Ok(Response {
            requested: request.model().clone(),
            model,
            usage,
            answers,
            raw: raw.into_boxed_slice(),
        }),
        Err(refusal) => Err(refused(refusal, Some(&document), raw)),
    }
}

/// The refusal, with the model and usage the decoded document carries as received (HOA-016).
fn refused(refusal: Refusal, document: Option<&Object>, raw: Vec<u8>) -> ResponseRefusal {
    let model = document
        .and_then(|d| string(d.get("model")))
        .and_then(|m| ModelId::try_new(m).ok()); // refuses an empty string
    let usage = document
        .and_then(|d| object(d.get("usage")))
        .map(|u| Box::new(u.clone()));
    ResponseRefusal {
        refusal,
        model,
        usage,
        raw: raw.into_boxed_slice(),
    }
}

type Parts = (ModelId, Object, Vec<(QuestionId, Answer)>);

fn decoded(request: &Request, document: &Object) -> Result<Parts, Refusal> {
    let model = string(document.get("model"))
        .and_then(|m| ModelId::try_new(m).ok())
        .ok_or_else(|| Refusal::new(Code::ModelMissing, "model"))?;
    let usage = match object(document.get("usage")) {
        Some(u) if u.get("input_tokens").is_some() && u.get("output_tokens").is_some() => u.clone(),
        _ => return Err(Refusal::new(Code::UsageMissing, "usage")),
    };
    let Some(answers) = object(document.get("answers")) else {
        return Err(Refusal::new(Code::AnswersMissing, "answers"));
    };
    types_match(request, answers)?;
    let mut out = Vec::with_capacity(answers.len());
    for (name, value) in answers.iter() {
        let question = request
            .question(name)
            .ok_or_else(|| Refusal::new(Code::AnswerSetMismatch, name))?;
        let Value::Object(answer) = value else {
            return Err(Refusal::new(Code::AnswerTypeMismatch, name));
        };
        out.push((QuestionId::new(name), check_answer(name, question, answer)?));
    }
    Ok((model, usage, out))
}

/// Names equal; each answer is an object whose type equals its question's (HOA-014).
fn types_match(request: &Request, answers: &Object) -> Result<(), Refusal> {
    if !keys_equal(answers, request.questions().map(|(id, _)| id.as_str())) {
        return Err(Refusal::new(Code::AnswerSetMismatch, "answers"));
    }
    for (name, value) in answers.iter() {
        let kind = request.question(name).map(Question::kind);
        let matches = match (object(Some(value)), kind) {
            (Some(answer), Some(kind)) => {
                matches!(answer.get("type"), Some(Value::String(t)) if t.as_ref() == kind)
            }
            _ => false,
        };
        if !matches {
            return Err(Refusal::new(Code::AnswerTypeMismatch, name));
        }
    }
    Ok(())
}

fn check_answer(name: &str, question: &Question, answer: &Object) -> Result<Answer, Refusal> {
    match question {
        Question::Noul => Ok(Answer::Noul {
            noul: probability(answer.get("noul"), Code::ProbabilityOutOfRange, name)?,
        }),
        Question::Choice { criteria } => choice(name, criteria, answer),
        Question::Score { levels } => score(name, *levels, answer),
        #[cfg(feature = "experimental-box")]
        Question::Box => boxed(name, answer),
    }
}

fn distribution(name: &str, probs: &Object) -> Result<Vec<(Box<str>, Probability)>, Refusal> {
    probs
        .iter()
        .map(|(k, v)| {
            Ok((
                Box::from(k),
                probability(Some(v), Code::ProbabilityOutOfRange, name)?,
            ))
        })
        .collect()
}

fn choice(name: &str, criteria: &[Box<str>], answer: &Object) -> Result<Answer, Refusal> {
    let refuse = |code| Refusal::new(code, name);
    let chosen = match answer.get("choice") {
        Some(Value::String(c)) if criteria.iter().any(|k| k == c) => c.clone(),
        _ => return Err(refuse(Code::ChoiceNotInCriteria)),
    };
    let probs = object(answer.get("probabilities"))
        .filter(|p| keys_equal(p, criteria.iter().map(AsRef::as_ref)))
        .ok_or_else(|| refuse(Code::ProbabilityKeysMismatch))?;
    let probabilities = distribution(name, probs)?;
    let confidence = confidence(answer.get("confidence"), name)?;
    Ok(Answer::Choice {
        choice: chosen,
        probabilities,
        confidence,
    })
}

fn score(name: &str, levels: usize, answer: &Object) -> Result<Answer, Refusal> {
    let refuse = |code| Refusal::new(code, name);
    let keys: Vec<String> = (0..levels).map(|i| i.to_string()).collect();
    let probs = object(answer.get("probabilities"))
        .filter(|p| keys_equal(p, keys.iter().map(String::as_str)))
        .ok_or_else(|| refuse(Code::ScoreKeysMismatch))?;
    let legend = object(answer.get("legend"))
        .filter(|l| keys_equal(l, keys.iter().map(String::as_str)))
        .ok_or_else(|| refuse(Code::LegendMismatch))?;
    let probabilities = distribution(name, probs)?;
    let score = number(answer.get("score")).ok_or_else(|| refuse(Code::ScoreNotFinite))?;
    let confidence = confidence(answer.get("confidence"), name)?;
    Ok(Answer::Score {
        score,
        probabilities,
        legend: legend.clone(),
        confidence,
    })
}

#[cfg(feature = "experimental-box")]
fn boxed(name: &str, answer: &Object) -> Result<Answer, Refusal> {
    let refuse = |code| Refusal::new(code, name);
    let edges = object(answer.get("box"))
        .filter(|b| keys_equal(b, ["top", "bottom", "left", "right"].into_iter()))
        .ok_or_else(|| refuse(Code::BoxShape))?;
    for (_, value) in edges.iter() {
        let _edge = probability(Some(value), Code::BoxEdgeOutOfRange, name)?;
    }
    let edge = |key| number(edges.get(key)).unwrap_or(f64::NAN);
    let confidence = match answer.get("confidence") {
        None | Some(Value::Null) => None,
        value => Some(confidence(value, name)?),
    };
    let edges = BoxEdges {
        top: edge("top"),
        bottom: edge("bottom"),
        left: edge("left"),
        right: edge("right"),
    };
    Ok(Answer::Box { edges, confidence })
}
