//! Scalar fields under the protobuf JSON mapping, as `tools/ref/a2a_wire.py` `scalar_ok`.

use hoa_core::json::Value;

use crate::schema::{self, Kind};
use crate::wire::WireCode;

/// Checks a value that is not a message.
pub(super) fn check(kind: Kind, value: &Value) -> Result<(), WireCode> {
    let ok = match kind {
        Kind::String => matches!(value, Value::String(_)),
        Kind::Bool => matches!(value, Value::Bool(_)),
        Kind::Int32 => integer(value, Width::Int32),
        Kind::Int64 => integer(value, Width::Int64),
        Kind::Bytes => matches!(value, Value::String(s) if base64(s)),
        Kind::Enum(name) => match value {
            Value::Number(_) => integer(value, Width::Int32),
            Value::String(s) => schema::enum_values(name).is_some_and(|v| v.contains(&&**s)),
            _ => false,
        },
        Kind::Timestamp => matches!(value, Value::String(s) if timestamp(s)),
        Kind::Struct | Kind::Empty => matches!(value, Value::Object(_)),
        Kind::Value | Kind::Message(_) => true,
    };
    if ok { Ok(()) } else { Err(code(kind)) }
}

const fn code(kind: Kind) -> WireCode {
    match kind {
        Kind::Int32 | Kind::Int64 => WireCode::BadInteger,
        Kind::Bytes => WireCode::BadBase64,
        Kind::Enum(_) => WireCode::BadEnum,
        Kind::Timestamp => WireCode::BadTimestamp,
        Kind::String | Kind::Bool | Kind::Struct | Kind::Empty | Kind::Value | Kind::Message(_) => {
            WireCode::WrongType
        }
    }
}

#[derive(Clone, Copy)]
enum Width {
    Int32,
    Int64,
}

/// An integral number in range (the double nearest its text), or a decimal string in range.
fn integer(value: &Value, width: Width) -> bool {
    match value {
        Value::Number(n) => {
            let v = n.value();
            let in_range = match width {
                Width::Int32 => (-2_147_483_648.0..=2_147_483_647.0).contains(&v),
                Width::Int64 => {
                    (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&v)
                }
            };
            in_range && v.trunc().to_bits() == v.to_bits()
        }
        Value::String(s) => decimal(s).is_some_and(|i| match width {
            Width::Int32 => i32::try_from(i).is_ok(),
            Width::Int64 => i64::try_from(i).is_ok(),
        }),
        _ => false,
    }
}

/// `-?[0-9]+` as a number, or `None`; more than 38 digits cannot be in any range here.
fn decimal(text: &str) -> Option<i128> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if significant.len() > 38 {
        return Some(i128::MAX);
    }
    text.parse::<i128>().ok()
}

fn base64(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    let pad = text.len().saturating_sub(body.len());
    let alphabet = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'_' | b'-');
    if pad > 2 || !body.bytes().all(alphabet) || body.len() % 4 == 1 {
        return false;
    }
    pad == 0 || text.len().is_multiple_of(4)
}

/// RFC 3339: `YYYY-MM-DD[Tt]hh:mm:ss(.d{1,9})?([Zz]|[+-]hh:mm)`, ASCII digits, whole string.
fn timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = |from: usize, to: usize| {
        b.get(from..to)
            .is_some_and(|s| s.iter().all(u8::is_ascii_digit))
    };
    let at = |i: usize, set: &[u8]| b.get(i).is_some_and(|c| set.contains(c));
    let head = digits(0, 4)
        && at(4, b"-")
        && digits(5, 7)
        && at(7, b"-")
        && digits(8, 10)
        && at(10, b"Tt")
        && digits(11, 13)
        && at(13, b":")
        && digits(14, 16)
        && at(16, b":")
        && digits(17, 19);
    if !head {
        return false;
    }
    let mut end = 19;
    if at(end, b".") {
        let run = b
            .get(20..)
            .map_or(0, |r| r.iter().take_while(|c| c.is_ascii_digit()).count());
        if run == 0 || run > 9 {
            return false;
        }
        end = 20 + run;
    }
    match b.get(end) {
        Some(b'Z' | b'z') => b.len() == end + 1,
        Some(b'+' | b'-') => {
            digits(end + 1, end + 3)
                && at(end + 3, b":")
                && digits(end + 4, end + 6)
                && b.len() == end + 6
        }
        _ => false,
    }
}
