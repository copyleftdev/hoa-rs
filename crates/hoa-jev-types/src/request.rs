//! Requests (RFC-0005, HOA-011, HOA-012). A request is validated before any byte is sent.

use hoa_core::json::{self, Object, Value};
use hoa_core::{ModelId, QuestionId, ResourceLimits};

use crate::refusal::{Code, Refusal};
use crate::shape::{nesting, object, string};

/// Choice criteria bounds (pin jev-openapi `ChoiceQuestion.criteria` min/maxProperties).
pub(crate) const CHOICE_CRITERIA: core::ops::RangeInclusive<usize> = 1..=255;
/// Score criteria bounds (pin jev-openapi `ScoreQuestion.criteria` min/maxItems).
pub(crate) const SCORE_CRITERIA: core::ops::RangeInclusive<usize> = 1..=10;

/// One question, by kind, with what its answer is checked against.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Question {
    /// A yes-or-no question; its answer is one probability.
    Noul,
    /// Pick one of the named criteria.
    Choice {
        /// Criterion names, in wire order.
        criteria: Vec<Box<str>>,
    },
    /// Rate on `levels` levels, keyed "0" to "levels - 1".
    Score {
        /// Number of levels.
        levels: usize,
    },
    /// Locate a region in an image (experimental).
    #[cfg(feature = "experimental-box")]
    Box,
}

impl Question {
    /// The wire name of this kind.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Noul => "noul",
            Self::Choice { .. } => "choice",
            Self::Score { .. } => "score",
            #[cfg(feature = "experimental-box")]
            Self::Box => "box",
        }
    }
}

/// Capabilities the consumer opts into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestOptions {
    /// Allow Box questions and image `assets` (HOA-012). Exists only with `experimental-box`.
    #[cfg(feature = "experimental-box")]
    pub experimental_box: bool,
}

impl RequestOptions {
    const fn experimental(self) -> bool {
        #[cfg(feature = "experimental-box")]
        return self.experimental_box;
        #[cfg(not(feature = "experimental-box"))]
        return false;
    }
}

/// A validated request: its model selector, its questions in wire order, and its document.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    model: ModelId,
    questions: Vec<(QuestionId, Question)>,
    /// Positions in `questions`, sorted by name, so a lookup is a binary search (#55).
    by_name: Vec<usize>,
    document: Object,
}

impl Request {
    /// The model selector the request names, such as `jev-latest`.
    #[must_use]
    pub const fn model(&self) -> &ModelId {
        &self.model
    }

    /// Questions in wire order.
    pub fn questions(&self) -> impl Iterator<Item = (&QuestionId, &Question)> {
        self.questions.iter().map(|(id, q)| (id, q))
    }

    /// The question named `name`, found by binary search over the names (#55).
    #[must_use]
    pub fn question(&self, name: &str) -> Option<&Question> {
        let at = self
            .by_name
            .binary_search_by(|&i| name_at(&self.questions, i).cmp(name))
            .ok()?;
        let found = self.by_name.get(at).and_then(|&i| self.questions.get(i));
        debug_assert!(found.is_none_or(|(id, _)| id.as_str() == name));
        found.map(|(_, q)| q)
    }

    /// The whole decoded document, including `state` and each question's `instructions`.
    #[must_use]
    pub const fn document(&self) -> &Object {
        &self.document
    }
}

/// Validate request bytes exactly as `tools/ref/jev.py` `validate_request` does.
///
/// # Errors
/// The first refusal, in the reference's order. A refused request is never transmitted.
pub fn validate_request(raw: &[u8], options: RequestOptions) -> Result<Request, Refusal> {
    let Value::Object(document) = json::decode(raw, ResourceLimits::JEV_REQUEST)? else {
        return Err(Refusal::new(Code::RequestNotObject, "request"));
    };
    let model = string(document.get("model"))
        .and_then(|m| ModelId::try_new(m).ok())
        .ok_or_else(|| Refusal::new(Code::ModelMissing, "model"))?;
    let Some(state) = document.get("state") else {
        return Err(Refusal::new(Code::StateMissing, "state"));
    };
    nesting(Some(state), "state")?;
    let questions = match object(document.get("questions")) {
        Some(q) if !q.is_empty() => q,
        _ => return Err(Refusal::new(Code::NoQuestions, "questions")),
    };
    let mut parsed = Vec::with_capacity(questions.len());
    for (name, value) in questions.iter() {
        parsed.push((
            QuestionId::new(name),
            question(name, value, options.experimental())?,
        ));
    }
    if document.get("assets").is_some() && !options.experimental() {
        return Err(Refusal::new(Code::ExperimentalDisabled, "assets"));
    }
    let by_name = sorted_by_name(&parsed);
    Ok(Request {
        model,
        questions: parsed,
        by_name,
        document,
    })
}

fn name_at(questions: &[(QuestionId, Question)], i: usize) -> &str {
    questions.get(i).map_or("", |(id, _)| id.as_str())
}

/// Positions of `questions` ordered by name. Names are unique: the decoder refuses a
/// repeated key, so the order is total and a binary search finds the one match.
fn sorted_by_name(questions: &[(QuestionId, Question)]) -> Vec<usize> {
    let mut by_name: Vec<usize> = (0..questions.len()).collect();
    by_name.sort_unstable_by(|&a, &b| name_at(questions, a).cmp(name_at(questions, b)));
    debug_assert!(
        by_name
            .windows(2)
            .all(|w| matches!(w, [a, b] if name_at(questions, *a) < name_at(questions, *b)))
    );
    by_name
}

fn question(name: &str, value: &Value, experimental: bool) -> Result<Question, Refusal> {
    let refuse = |code| Refusal::new(code, name);
    let Value::Object(q) = value else {
        return Err(refuse(Code::UnknownQuestionType));
    };
    let kind = match q.get("type") {
        Some(Value::String(k)) if matches!(k.as_ref(), "noul" | "choice" | "score" | "box") => k,
        _ => return Err(refuse(Code::UnknownQuestionType)),
    };
    if kind.as_ref() == "box" && !experimental {
        return Err(refuse(Code::ExperimentalDisabled));
    }
    nesting(q.get("instructions"), name)?;
    let criteria = q.get("criteria");
    nesting(criteria, name)?;
    match kind.as_ref() {
        "choice" => match criteria {
            Some(Value::Object(c)) if CHOICE_CRITERIA.contains(&c.len()) => Ok(Question::Choice {
                criteria: c.iter().map(|(k, _)| Box::from(k)).collect(),
            }),
            _ => Err(refuse(Code::ChoiceCriteriaCount)),
        },
        "score" => match criteria {
            Some(Value::Array(c)) if SCORE_CRITERIA.contains(&c.len()) => {
                Ok(Question::Score { levels: c.len() })
            }
            _ => Err(refuse(Code::ScoreCriteriaCount)),
        },
        "noul" => noul(criteria).map_err(|()| refuse(Code::NoulCriteriaShape)),
        // Only "box" is left, and only when `experimental` is true.
        #[cfg(feature = "experimental-box")]
        _ => Ok(Question::Box),
        // Without the feature no Box question exists and `experimental` is always false, so
        // this is never reached; refusing keeps it so.
        #[cfg(not(feature = "experimental-box"))]
        _ => Err(refuse(Code::ExperimentalDisabled)),
    }
}

fn noul(criteria: Option<&Value>) -> Result<Question, ()> {
    match criteria {
        None | Some(Value::Null) => Ok(Question::Noul),
        Some(Value::Object(c)) if c.iter().all(|(k, _)| k == "true" || k == "false") => {
            Ok(Question::Noul)
        }
        _ => Err(()),
    }
}
