//! Canonical text shared by the differential oracles (`tools/rust_diff.py`). It equals Python's
//! `json.dumps(..., ensure_ascii=True, separators=(",", ":"))`.

use core::fmt::Write as _;

use hoa_core::json::Value;

/// Bytes from lowercase or uppercase hex, or `None`.
pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes = text.as_bytes();
    (0..text.len() / 2)
        .map(|i| {
            let pair = bytes.get(2 * i..2 * i + 2)?;
            u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()
        })
        .collect()
}

pub(crate) fn escape(out: &mut String, prefix: &str, text: &str) {
    out.push('"');
    for c in prefix.chars().chain(text.chars()) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ok = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

enum Work<'a> {
    Value(&'a Value),
    Text(&'static str),
    Key(&'a str),
}

pub(crate) fn canonical(root: &Value) -> String {
    let mut out = String::new();
    let mut stack = vec![Work::Value(root)];
    while let Some(work) = stack.pop() {
        match work {
            Work::Text(text) => out.push_str(text),
            Work::Key(key) => {
                escape(&mut out, "", key);
                out.push(':');
            }
            Work::Value(Value::Null) => out.push_str("null"),
            Work::Value(Value::Bool(b)) => out.push_str(if *b { "true" } else { "false" }),
            Work::Value(Value::String(s)) => escape(&mut out, "S", s),
            Work::Value(Value::Number(n)) => {
                let tag = format!("N{:016x}:", n.value().to_bits());
                escape(&mut out, &tag, n.text());
            }
            Work::Value(Value::Array(items)) => {
                out.push('[');
                stack.push(Work::Text("]"));
                for (i, item) in items.iter().enumerate().rev() {
                    stack.push(Work::Value(item));
                    if i > 0 {
                        stack.push(Work::Text(","));
                    }
                }
            }
            Work::Value(Value::Object(object)) => {
                out.push('{');
                stack.push(Work::Text("}"));
                let members: Vec<_> = object.iter().collect();
                for (i, (key, value)) in members.into_iter().enumerate().rev() {
                    stack.push(Work::Value(value));
                    stack.push(Work::Key(key));
                    if i > 0 {
                        stack.push(Work::Text(","));
                    }
                }
            }
        }
    }
    out
}
