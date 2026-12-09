//! Refusals. Every code's name equals the reference's.

use core::fmt;

use hoa_core::json::{DecodeCode, DecodeError, Object};
use hoa_core::{ExecutionCertainty, ModelId};

/// Why a Jev request or response is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Code {
    /// The bytes are not an acceptable JSON document.
    Decode(DecodeCode),
    /// The request is not an object.
    RequestNotObject,
    /// `model` is missing, not a string, or empty.
    ModelMissing,
    /// `state` is missing.
    StateMissing,
    /// `state`, `instructions` or `criteria` nests deeper than 64.
    NestingTooDeep,
    /// `questions` is missing, not an object, or empty.
    NoQuestions,
    /// A question is not an object or names an unknown type.
    UnknownQuestionType,
    /// A Box question or `assets` without the `experimental-box` capability.
    ExperimentalDisabled,
    /// Choice criteria outside 1 to 255 entries.
    ChoiceCriteriaCount,
    /// Score criteria outside 1 to 10 levels.
    ScoreCriteriaCount,
    /// Noul criteria other than an object keyed by `true` and `false`.
    NoulCriteriaShape,
    /// The response is not an object.
    ResponseNotObject,
    /// `usage` is missing or lacks `input_tokens` or `output_tokens`.
    UsageMissing,
    /// `answers` is missing or not an object.
    AnswersMissing,
    /// Answer names differ from question names.
    AnswerSetMismatch,
    /// An answer's type differs from its question's.
    AnswerTypeMismatch,
    /// A Choice answer names no criterion.
    ChoiceNotInCriteria,
    /// Choice probabilities are not keyed by exactly the criteria.
    ProbabilityKeysMismatch,
    /// A probability or `noul` value is not a number in [0, 1].
    ProbabilityOutOfRange,
    /// A confidence is not a number in [0, 1].
    ConfidenceOutOfRange,
    /// Score probabilities are not keyed by exactly "0" to "n-1".
    ScoreKeysMismatch,
    /// The Score legend is not keyed by exactly "0" to "n-1".
    LegendMismatch,
    /// A Score answer's `score` is not a number.
    ScoreNotFinite,
    /// A Box answer's `box` is not exactly top, bottom, left and right.
    BoxShape,
    /// A Box edge is not a number in [0, 1].
    BoxEdgeOutOfRange,
}

impl Code {
    /// The reference's name for this code.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Decode(code) => code.name(),
            Self::RequestNotObject => "request_not_object",
            Self::ModelMissing => "model_missing",
            Self::StateMissing => "state_missing",
            Self::NestingTooDeep => "nesting_too_deep",
            Self::NoQuestions => "no_questions",
            Self::UnknownQuestionType => "unknown_question_type",
            Self::ExperimentalDisabled => "experimental_disabled",
            Self::ChoiceCriteriaCount => "choice_criteria_count",
            Self::ScoreCriteriaCount => "score_criteria_count",
            Self::NoulCriteriaShape => "noul_criteria_shape",
            Self::ResponseNotObject => "response_not_object",
            Self::UsageMissing => "usage_missing",
            Self::AnswersMissing => "answers_missing",
            Self::AnswerSetMismatch => "answer_set_mismatch",
            Self::AnswerTypeMismatch => "answer_type_mismatch",
            Self::ChoiceNotInCriteria => "choice_not_in_criteria",
            Self::ProbabilityKeysMismatch => "probability_keys_mismatch",
            Self::ProbabilityOutOfRange => "probability_out_of_range",
            Self::ConfidenceOutOfRange => "confidence_out_of_range",
            Self::ScoreKeysMismatch => "score_keys_mismatch",
            Self::LegendMismatch => "legend_mismatch",
            Self::ScoreNotFinite => "score_not_finite",
            Self::BoxShape => "box_shape",
            Self::BoxEdgeOutOfRange => "box_edge_out_of_range",
        }
    }
}

/// A refusal: its code and where it applies (a question name, a field, or a byte offset).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// What was wrong.
    pub code: Code,
    /// Where, for a person reading it.
    pub at: Box<str>,
}

impl Refusal {
    pub(crate) fn new(code: Code, at: &str) -> Self {
        Self {
            code,
            at: Box::from(at),
        }
    }

    /// A refused request is never sent, so the remote cannot have acted on it (HOA-012).
    #[must_use]
    pub const fn request_certainty(&self) -> ExecutionCertainty {
        ExecutionCertainty::NotTransmitted
    }
}

impl From<DecodeError> for Refusal {
    fn from(error: DecodeError) -> Self {
        Self {
            code: Code::Decode(error.code),
            at: format!("byte {}", error.offset).into(),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.name(), self.at)
    }
}

impl core::error::Error for Refusal {}

/// A refused response, with the exact bytes that were received (HOA-013), and the model and
/// usage it carried (HOA-016), taken from the document the validator already decoded so that no
/// caller decodes it again (#64). Not `Eq`: `usage` may hold numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct ResponseRefusal {
    /// Why it was refused.
    pub refusal: Refusal,
    /// `model`, exactly as received: present when the body is a JSON object whose `model` is a
    /// non-empty string that is a valid model ID, and `None` otherwise; never inferred.
    pub model: Option<ModelId>,
    /// `usage`, exactly as received: present when the body is a JSON object whose `usage` is an
    /// object, whatever its members, and `None` otherwise.
    pub usage: Option<Box<Object>>,
    /// The response exactly as received.
    pub raw: Box<[u8]>,
}

impl fmt::Display for ResponseRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({} bytes kept)", self.refusal, self.raw.len())
    }
}

impl core::error::Error for ResponseRefusal {}
