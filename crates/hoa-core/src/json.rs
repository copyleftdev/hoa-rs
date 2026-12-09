//! Strict, bounded, iterative JSON decoding (RFC-0005, RFC-0006, RFC-0012; HOA-011, HOA-015).
//!
//! Refuses rather than repairs. Each refusal carries the code `tools/ref/jev.py` uses, and the
//! decoder raises it at the same point of the document the reference does:
//! size, then BOM, then UTF-8, then one left-to-right pass in which a repeated key is reported
//! when its object closes, as Python's `object_pairs_hook` does.
//!
//! Every number keeps its wire text beside the nearest IEEE-754 double, so nothing downstream
//! can normalize, clamp or round it unseen. Objects keep their members in wire order.
//!
//! There is no recursion: nesting lives on an explicit stack bounded by
//! [`ResourceLimits::max_depth`], and the main loop is bounded by the input length.

use alloc::collections::BTreeSet;
use core::fmt;

use crate::ResourceLimits;

/// Why bytes are not an acceptable JSON document. Names equal the reference's codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeCode {
    /// More bytes than `max_bytes`.
    BodyTooLarge,
    /// The document starts with a UTF-8 byte order mark.
    BomPresent,
    /// The bytes are not UTF-8.
    InvalidUtf8,
    /// The text is not JSON.
    MalformedJson,
    /// An object repeats a key.
    DuplicateKey,
    /// `NaN`, `Infinity`, `-Infinity`, or a number outside the finite doubles.
    NonFiniteNumber,
    /// Arrays and objects nest deeper than `max_depth`.
    NestingTooDeep,
    /// More members or elements in one container than `max_items`.
    TooManyItems,
    /// A `\u` escape names half of a UTF-16 surrogate pair (finding F-15).
    LoneSurrogate,
}

impl DecodeCode {
    /// The reference's code for this refusal.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::BodyTooLarge => "body_too_large",
            Self::BomPresent => "bom_present",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::MalformedJson => "malformed_json",
            Self::DuplicateKey => "duplicate_key",
            Self::NonFiniteNumber => "non_finite_number",
            Self::NestingTooDeep => "nesting_too_deep",
            Self::TooManyItems => "too_many_items",
            Self::LoneSurrogate => "lone_surrogate",
        }
    }
}

/// A refusal and the byte offset where it was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// What was wrong.
    pub code: DecodeCode,
    /// Byte offset into the input.
    pub offset: usize,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.code.name(), self.offset)
    }
}

impl core::error::Error for DecodeError {}

/// A finite JSON number: its wire text and the double nearest to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    value: f64,
    text: Box<str>,
}

impl Number {
    /// The nearest IEEE-754 double to the wire text, never adjusted.
    #[must_use]
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// The number exactly as it appeared on the wire.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// An object's members, in wire order, with unique keys.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Object {
    members: Vec<(Box<str>, Value)>,
}

impl Object {
    /// The value under `key`, if any.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.members
            .iter()
            .find(|(k, _)| k.as_ref() == key)
            .map(|(_, v)| v)
    }

    /// Members in wire order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.members.iter().map(|(k, v)| (k.as_ref(), v))
    }

    /// Number of members.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.members.len()
    }

    /// Whether the object has no members.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

/// A decoded JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A finite number.
    Number(Number),
    /// A string of Unicode scalar values.
    String(Box<str>),
    /// An array.
    Array(Vec<Value>),
    /// An object.
    Object(Object),
}

/// Decode one document under `limits`.
///
/// # Errors
/// The first refusal, in the reference's order.
pub fn decode(raw: &[u8], limits: ResourceLimits) -> Result<Value, DecodeError> {
    if raw.len() > limits.max_bytes {
        return Err(DecodeError {
            code: DecodeCode::BodyTooLarge,
            offset: limits.max_bytes,
        });
    }
    if raw.starts_with(b"\xef\xbb\xbf") {
        return Err(DecodeError {
            code: DecodeCode::BomPresent,
            offset: 0,
        });
    }
    if let Err(error) = core::str::from_utf8(raw) {
        return Err(DecodeError {
            code: DecodeCode::InvalidUtf8,
            offset: error.valid_up_to(),
        });
    }
    if let Some(offset) = depth_over(raw, limits.max_depth) {
        return Err(DecodeError {
            code: DecodeCode::NestingTooDeep,
            offset,
        });
    }
    Parser {
        bytes: raw,
        pos: 0,
        limits,
        stack: Vec::new(),
    }
    .run()
}

/// Structural pre-pass, identical to the reference's `depth_over`: the offset of the first
/// opening bracket outside a string that takes the running depth past `limit`. Closing
/// brackets never take the count below zero. Runs before parsing, so a too-deep document is
/// refused before anything inside it is read.
fn depth_over(raw: &[u8], limit: usize) -> Option<usize> {
    let (mut level, mut in_string, mut escaped) = (0usize, false, false);
    for (offset, &byte) in raw.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else if byte == b'"' {
            in_string = true;
        } else if byte == b'[' || byte == b'{' {
            level += 1;
            if level > limit {
                return Some(offset);
            }
        } else if byte == b']' || byte == b'}' {
            level = level.saturating_sub(1);
        }
    }
    None
}

enum Frame {
    Array(Vec<Value>),
    Object(Vec<(Box<str>, Value)>, Option<Box<str>>),
}

enum State {
    Value,
    Key,
    Complete(Value),
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    limits: ResourceLimits,
    stack: Vec<Frame>,
}

const fn is_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

impl Parser<'_> {
    fn fail<T>(&self, code: DecodeCode) -> Result<T, DecodeError> {
        Err(DecodeError {
            code,
            offset: self.pos,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(is_ws) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            return true;
        }
        false
    }

    fn rest_starts_with(&self, text: &[u8]) -> bool {
        self.bytes
            .get(self.pos..)
            .is_some_and(|rest| rest.starts_with(text))
    }

    /// Each step consumes at least one byte or closes one container, so the loop ends within
    /// twice the input length plus a few steps.
    fn run(mut self) -> Result<Value, DecodeError> {
        let bound = self.bytes.len().saturating_mul(2).saturating_add(4);
        let mut state = State::Value;
        for _ in 0..bound {
            state = match state {
                State::Value => self.value()?,
                State::Key => self.key()?,
                State::Complete(value) => match self.complete(value)? {
                    Ok(done) => return Ok(done),
                    Err(next) => next,
                },
            };
        }
        debug_assert!(false, "decoder loop bound reached");
        self.fail(DecodeCode::MalformedJson)
    }

    /// The pre-pass already bounds depth; this check keeps the stack bounded on its own.
    fn open(&mut self, frame: Frame) -> Result<(), DecodeError> {
        if self.stack.len() >= self.limits.max_depth {
            return self.fail(DecodeCode::NestingTooDeep);
        }
        self.pos += 1;
        self.stack.push(frame);
        Ok(())
    }

    fn value(&mut self) -> Result<State, DecodeError> {
        self.skip_ws();
        let Some(byte) = self.peek() else {
            return self.fail(DecodeCode::MalformedJson);
        };
        let value = match byte {
            b'{' => return self.open_object(),
            b'[' => return self.open_array(),
            b'"' => Value::String(self.string()?),
            b't' => self.literal(b"true", Value::Bool(true))?,
            b'f' => self.literal(b"false", Value::Bool(false))?,
            b'n' => self.literal(b"null", Value::Null)?,
            b'N' | b'I' | b'-' | b'0'..=b'9' => Value::Number(self.number()?),
            _ => return self.fail(DecodeCode::MalformedJson),
        };
        Ok(State::Complete(value))
    }

    fn open_object(&mut self) -> Result<State, DecodeError> {
        self.open(Frame::Object(Vec::new(), None))?;
        self.skip_ws();
        if self.eat(b'}') {
            let _closed = self.stack.pop();
            return Ok(State::Complete(Value::Object(Object::default())));
        }
        Ok(State::Key)
    }

    fn open_array(&mut self) -> Result<State, DecodeError> {
        self.open(Frame::Array(Vec::new()))?;
        self.skip_ws();
        if self.eat(b']') {
            let _closed = self.stack.pop();
            return Ok(State::Complete(Value::Array(Vec::new())));
        }
        Ok(State::Value)
    }

    fn key(&mut self) -> Result<State, DecodeError> {
        self.skip_ws();
        if self.peek() != Some(b'"') {
            return self.fail(DecodeCode::MalformedJson);
        }
        let key = self.string()?;
        self.skip_ws();
        if !self.eat(b':') {
            return self.fail(DecodeCode::MalformedJson);
        }
        match self.stack.last_mut() {
            Some(Frame::Object(_, pending)) => *pending = Some(key),
            _ => return self.fail(DecodeCode::MalformedJson),
        }
        Ok(State::Value)
    }

    /// Attach a finished value to its container. `Ok(Ok(v))` is the whole document.
    fn complete(&mut self, value: Value) -> Result<Result<Value, State>, DecodeError> {
        let max_items = self.limits.max_items;
        let count = match self.stack.last_mut() {
            None => return self.finish(value).map(Ok),
            Some(Frame::Array(items)) => {
                items.push(value);
                items.len()
            }
            Some(Frame::Object(members, pending)) => {
                let Some(key) = pending.take() else {
                    return self.fail(DecodeCode::MalformedJson);
                };
                members.push((key, value));
                members.len()
            }
        };
        if count > max_items {
            return self.fail(DecodeCode::TooManyItems);
        }
        self.skip_ws();
        self.after_member().map(Err)
    }

    fn after_member(&mut self) -> Result<State, DecodeError> {
        let in_object = matches!(self.stack.last(), Some(Frame::Object(..)));
        let close = if in_object { b'}' } else { b']' };
        if self.eat(b',') {
            return Ok(if in_object { State::Key } else { State::Value });
        }
        if !self.eat(close) {
            return self.fail(DecodeCode::MalformedJson);
        }
        match self.stack.pop() {
            Some(Frame::Array(items)) => Ok(State::Complete(Value::Array(items))),
            Some(Frame::Object(members, _)) => {
                let mut seen = BTreeSet::new();
                if members.iter().any(|(k, _)| !seen.insert(k.as_ref())) {
                    return self.fail(DecodeCode::DuplicateKey);
                }
                Ok(State::Complete(Value::Object(Object { members })))
            }
            None => self.fail(DecodeCode::MalformedJson),
        }
    }

    fn finish(&mut self, value: Value) -> Result<Value, DecodeError> {
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return self.fail(DecodeCode::MalformedJson);
        }
        Ok(value)
    }

    fn literal(&mut self, text: &[u8], value: Value) -> Result<Value, DecodeError> {
        if !self.rest_starts_with(text) {
            return self.fail(DecodeCode::MalformedJson);
        }
        self.pos += text.len();
        Ok(value)
    }
}

mod canonical;
mod encode;
mod scalar;

pub use canonical::{canonical, key_order, write_number, write_string};
pub use encode::encode;

#[cfg(test)]
mod tests {
    use super::*;

    const JEV: ResourceLimits = ResourceLimits::JEV_REQUEST;

    fn code(raw: &[u8], limits: ResourceLimits) -> &'static str {
        decode(raw, limits).map_or_else(|e| e.code.name(), |_| "accept")
    }

    fn nested(depth: usize) -> Vec<u8> {
        let mut raw = vec![b'['; depth];
        raw.extend(vec![b']'; depth]);
        raw
    }

    #[test]
    fn depth_bound_is_exact() {
        assert_eq!(code(&nested(67), JEV), "accept");
        assert_eq!(code(&nested(68), JEV), "nesting_too_deep");
        let err = decode(&nested(68), JEV).unwrap_err();
        assert_eq!(err.offset, 67);
    }

    #[test]
    fn brackets_inside_strings_do_not_count() {
        let mut raw = b"[\"".to_vec();
        raw.extend(vec![b'['; 100]);
        raw.extend(b"\\\"\"]");
        assert_eq!(code(&raw, JEV), "accept");
    }

    #[test]
    fn size_is_checked_first_and_inclusive() {
        let small = ResourceLimits {
            max_bytes: 4,
            ..JEV
        };
        assert_eq!(code(b"[1,2]", small), "body_too_large");
        assert_eq!(code(b"[12]", small), "accept");
        assert_eq!(
            code(
                b"\xef\xbb\xbf[]",
                ResourceLimits {
                    max_bytes: 4,
                    ..JEV
                }
            ),
            "body_too_large"
        );
    }

    #[test]
    fn item_bound_refuses_one_over() {
        let two = ResourceLimits {
            max_items: 2,
            ..JEV
        };
        assert_eq!(code(b"[1,2]", two), "accept");
        assert_eq!(code(b"[1,2,3]", two), "too_many_items");
        assert_eq!(code(br#"{"a":1,"b":2,"c":3}"#, two), "too_many_items");
    }

    #[test]
    fn numbers_keep_wire_text_and_exact_bits() {
        let Value::Array(items) = decode(b"[0.30000000000000004, -0, 1E2, 5e-324]", JEV).unwrap()
        else {
            panic!("not an array")
        };
        let numbers: Vec<&Number> = items
            .iter()
            .map(|v| match v {
                Value::Number(n) => n,
                _ => panic!("not a number"),
            })
            .collect();
        assert_eq!(numbers[0].text(), "0.30000000000000004");
        assert_eq!(numbers[0].value().to_bits(), (0.1f64 + 0.2).to_bits());
        assert_eq!(numbers[1].value().to_bits(), (-0.0f64).to_bits());
        assert_eq!(numbers[2].text(), "1E2");
        assert_eq!(numbers[3].value().to_bits(), 1);
    }

    #[test]
    fn refusals_carry_reference_codes() {
        for (raw, want) in [
            (&b"{\"a\":1,\"a\":2}"[..], "duplicate_key"),
            (b"{\"a\":{\"b\":1,\"b\":1},\"c\":NaN}", "duplicate_key"),
            (b"{\"c\":NaN,\"a\":1,\"a\":1}", "non_finite_number"),
            (b"[1e400]", "non_finite_number"),
            (b"[-Infinity]", "non_finite_number"),
            (b"[\"\\ud800\"]", "lone_surrogate"),
            (b"[\"\\ud800\\q\"]", "malformed_json"),
            (b"[\"\\ud83d\\ude00\"]", "accept"),
            (b"[01]", "malformed_json"),
            (b"[1.]", "malformed_json"),
            (b"[1,]", "malformed_json"),
            (b"[\"\x01\"]", "malformed_json"),
            (b"", "malformed_json"),
            (b"\xff", "invalid_utf8"),
        ] {
            assert_eq!(code(raw, JEV), want, "{}", String::from_utf8_lossy(raw));
        }
    }

    #[test]
    fn objects_keep_wire_order() {
        let Value::Object(o) = decode(br#"{"z":1,"a":2,"m":3}"#, JEV).unwrap() else {
            panic!("not an object")
        };
        let keys: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["z", "a", "m"]);
        assert!(o.get("a").is_some() && o.get("b").is_none());
    }
}
