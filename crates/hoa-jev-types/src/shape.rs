//! Small checks on decoded values, shared by requests and responses.

use hoa_core::json::{Object, Value};
use hoa_core::{Confidence, Probability};

use crate::refusal::{Code, Refusal};

/// Per-field nesting limit (pin jev-api-errors; `specs/jev/contract.toml` `nesting_max`).
pub(crate) const NESTING_MAX: usize = 64;

/// Depth of nested arrays and objects in `value`, iteratively; stops once past `limit`.
pub(crate) fn depth_over(value: &Value, limit: usize) -> bool {
    let mut stack = vec![(value, 0usize)];
    while let Some((node, level)) = stack.pop() {
        let children: Vec<&Value> = match node {
            Value::Array(items) => items.iter().collect(),
            Value::Object(object) => object.iter().map(|(_, v)| v).collect(),
            _ => continue,
        };
        let level = level + 1;
        if level > limit {
            return true;
        }
        stack.extend(children.into_iter().map(|child| (child, level)));
    }
    false
}

pub(crate) fn nesting(value: Option<&Value>, at: &str) -> Result<(), Refusal> {
    match value {
        Some(v) if depth_over(v, NESTING_MAX) => Err(Refusal::new(Code::NestingTooDeep, at)),
        _ => Ok(()),
    }
}

/// The string, if `value` is one. An empty model name is refused by `ModelId::try_new`.
pub(crate) fn string(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

pub(crate) fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(n)) => Some(n.value()),
        _ => None,
    }
}

/// A probability exactly as received, or the reference's refusal. Never clamped.
pub(crate) fn probability(
    value: Option<&Value>,
    code: Code,
    at: &str,
) -> Result<Probability, Refusal> {
    number(value)
        .and_then(|v| Probability::try_new(v).ok())
        .ok_or_else(|| Refusal::new(code, at))
}

pub(crate) fn confidence(value: Option<&Value>, at: &str) -> Result<Confidence, Refusal> {
    number(value)
        .and_then(|v| Confidence::try_new(v).ok())
        .ok_or_else(|| Refusal::new(Code::ConfidenceOutOfRange, at))
}

pub(crate) fn object(value: Option<&Value>) -> Option<&Object> {
    match value {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    }
}

/// Whether the object's keys are exactly `keys`, in any order.
pub(crate) fn keys_equal<'a>(object: &Object, keys: impl Iterator<Item = &'a str>) -> bool {
    let mut want: Vec<&str> = keys.collect();
    let mut have: Vec<&str> = object.iter().map(|(k, _)| k).collect();
    want.sort_unstable();
    have.sort_unstable();
    want == have
}
