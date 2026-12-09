//! Compact JSON encoding of a decoded [`Value`] (RFC-0007, HOA-018).
//!
//! Members stay in wire order, numbers are written as their wire text, and nothing is added, so
//! `decode(encode(v)) == v`. Strings escape `"`, `\` and control characters only: the short
//! forms `\b \f \n \r \t`, otherwise `\u00XX` in lowercase hex, as `tools/ref/a2a_wire.py`
//! (Python's `json.dumps` with `ensure_ascii=False`). The walk uses an explicit stack.

use alloc::vec::Vec;

use super::Value;

enum Frame<'a> {
    Value(&'a Value),
    Key(&'a str),
    Raw(&'static [u8]),
}

/// The compact JSON text of `value`.
#[must_use]
pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stack = alloc::vec![Frame::Value(value)];
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Raw(bytes) => out.extend_from_slice(bytes),
            Frame::Key(key) => {
                string(&mut out, key);
                out.push(b':');
            }
            Frame::Value(v) => value_frames(v, &mut out, &mut stack),
        }
    }
    out
}

fn value_frames<'a>(value: &'a Value, out: &mut Vec<u8>, stack: &mut Vec<Frame<'a>>) {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(n) => out.extend_from_slice(n.text().as_bytes()),
        Value::String(s) => string(out, s),
        Value::Array(items) => {
            out.push(b'[');
            stack.push(Frame::Raw(b"]"));
            for (i, item) in items.iter().enumerate().rev() {
                stack.push(Frame::Value(item));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
        Value::Object(object) => {
            out.push(b'{');
            stack.push(Frame::Raw(b"}"));
            let members: Vec<(&str, &Value)> = object.iter().collect();
            for (i, (key, member)) in members.into_iter().enumerate().rev() {
                stack.push(Frame::Value(member));
                stack.push(Frame::Key(key));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn string(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    for byte in text.bytes() {
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0c => out.extend_from_slice(b"\\f"),
            0x00..=0x1f => {
                out.extend_from_slice(b"\\u00");
                let high = HEX.get(usize::from(byte >> 4)).copied().unwrap_or(b'0');
                let low = HEX.get(usize::from(byte & 0x0f)).copied().unwrap_or(b'0');
                out.extend_from_slice(&[high, low]);
            }
            _ => out.push(byte),
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::encode;
    use crate::ResourceLimits;
    use crate::json::decode;

    #[test]
    fn decode_then_encode_gives_back_the_compact_text() {
        let raw = "{\"a\":[1,2.50,-0.0,1e3],\"b\":{\"c\":null,\"d\":true},\"e\":\"q\\\" \\\\ \\n\\u0001 é€𝄞\"}";
        let limits = ResourceLimits::JEV_REQUEST;
        let value = decode(raw.as_bytes(), limits).unwrap();
        assert_eq!(String::from_utf8(encode(&value)).unwrap(), raw);
        assert_eq!(decode(&encode(&value), limits).unwrap(), value);
    }
}
