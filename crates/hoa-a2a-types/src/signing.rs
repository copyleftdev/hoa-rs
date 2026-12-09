//! What an Agent Card signature covers (A2A §8.4.1, §8.4.3 steps 3-5; HOA-051).
//!
//! [`payload`] writes the card's RFC 8785 form while it strips it:
//! - `signatures` is excluded at the top level;
//! - a field the proto marks REQUIRED or `optional`, or a singular message field, stays as given;
//! - any other field is omitted at its default (`""`, `false`, a zero number or integer string,
//!   an empty array or map, an enum's first value), and JSON null is omitted.
//! - Members are written under their JSON name. A member no field names is kept as received
//!   (F-23), and free JSON (Struct, Value) is canonicalized as it is.
//!
//! Equals `tools/ref/a2a_sign.py` `payload`, held by `tools/a2a_diff.py`. The walk uses an
//! explicit stack.

use alloc::vec::Vec;

use hoa_core::json::{self, Number, Object, Value};

use crate::schema::{self, Field, Kind, Label, Message};
use crate::wire::A2aObject;

/// How a value is read: free JSON, or a message of the schema.
#[derive(Clone, Copy)]
enum Shape {
    Free,
    Card(&'static Message),
    Message(&'static Message),
    Items(&'static Message),
    Entries(&'static Message),
}

enum Frame<'a> {
    Value(Shape, &'a Value),
    Key(&'a str),
    Raw(&'static [u8]),
}

/// The bytes every signature of `card` covers; `None` if it is not an `AgentCard`.
#[must_use]
pub fn payload(card: &A2aObject) -> Option<Vec<u8>> {
    let message = schema::message("AgentCard").filter(|_| card.message() == "AgentCard")?;
    let mut out = Vec::new();
    let mut stack = alloc::vec![Frame::Value(Shape::Card(message), card.document())];
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Raw(bytes) => out.extend_from_slice(bytes),
            Frame::Key(key) => {
                json::write_string(key, &mut out);
                out.push(b':');
            }
            Frame::Value(shape, value) => step(shape, value, &mut out, &mut stack),
        }
    }
    Some(out)
}

fn step<'a>(shape: Shape, value: &'a Value, out: &mut Vec<u8>, stack: &mut Vec<Frame<'a>>) {
    match (shape, value) {
        (Shape::Card(m), Value::Object(o)) => object(stripped(m, o, true), out, stack),
        (Shape::Message(m), Value::Object(o)) => object(stripped(m, o, false), out, stack),
        (Shape::Items(m), Value::Array(items)) => {
            out.push(b'[');
            stack.push(Frame::Raw(b"]"));
            for (i, item) in items.iter().enumerate().rev() {
                stack.push(Frame::Value(Shape::Message(m), item));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
        (Shape::Entries(m), Value::Object(o)) => {
            let members = o.iter().map(|(k, v)| (k, Shape::Message(m), v)).collect();
            object(members, out, stack);
        }
        (_, Value::Array(items)) => {
            out.push(b'[');
            stack.push(Frame::Raw(b"]"));
            for (i, item) in items.iter().enumerate().rev() {
                stack.push(Frame::Value(Shape::Free, item));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
        (_, Value::Object(o)) => {
            let members = o.iter().map(|(k, v)| (k, Shape::Free, v)).collect();
            object(members, out, stack);
        }
        (_, scalar) => out.extend_from_slice(&json::canonical(scalar)),
    }
}

/// Writes `{`, then queues the members sorted by JCS order.
fn object<'a>(
    mut members: Vec<(&'a str, Shape, &'a Value)>,
    out: &mut Vec<u8>,
    stack: &mut Vec<Frame<'a>>,
) {
    members.sort_by(|a, b| json::key_order(a.0, b.0));
    out.push(b'{');
    stack.push(Frame::Raw(b"}"));
    for (i, (key, shape, value)) in members.into_iter().enumerate().rev() {
        stack.push(Frame::Value(shape, value));
        stack.push(Frame::Key(key));
        if i > 0 {
            stack.push(Frame::Raw(b","));
        }
    }
}

/// The members a message keeps, under their JSON names, with the shape of each value.
fn stripped<'a>(
    message: &'static Message,
    object: &'a Object,
    card: bool,
) -> Vec<(&'a str, Shape, &'a Value)> {
    let mut out = Vec::new();
    for (key, value) in object.iter() {
        let Some(field) = message
            .fields
            .iter()
            .find(|f| key == f.json || key == f.name)
        else {
            out.push((key, Shape::Free, value));
            continue;
        };
        if card && field.name == "signatures" || !keep(field, value) {
            continue;
        }
        out.push((field.json, shape(field), value));
    }
    out
}

fn shape(field: &Field) -> Shape {
    let Kind::Message(name) = field.kind else {
        return Shape::Free;
    };
    let Some(m) = schema::message(name) else {
        return Shape::Free;
    };
    match field.label {
        Label::Repeated => Shape::Items(m),
        Label::Map => Shape::Entries(m),
        Label::Single | Label::Optional => Shape::Message(m),
    }
}

fn keep(field: &Field, value: &Value) -> bool {
    match (field.label, value) {
        (_, Value::Null) => false,
        _ if field.required => true,
        (Label::Optional, _) => true,
        (Label::Repeated, Value::Array(items)) => !items.is_empty(),
        (Label::Map, Value::Object(entries)) => !entries.is_empty(),
        (Label::Repeated | Label::Map, _) => true,
        (Label::Single, _) => !is_default(field.kind, value),
    }
}

fn zero(n: &Number) -> bool {
    (n.value() + 0.0).to_bits() == 0
}

fn is_default(kind: Kind, value: &Value) -> bool {
    match (kind, value) {
        (Kind::String | Kind::Bytes, Value::String(s)) => s.is_empty(),
        (Kind::Bool, Value::Bool(b)) => !b,
        (Kind::Int32 | Kind::Int64 | Kind::Enum(_), Value::Number(n)) => zero(n),
        (Kind::Int32 | Kind::Int64, Value::String(s)) => {
            s.trim_start_matches('-').bytes().all(|b| b == b'0')
        }
        (Kind::Enum(name), Value::String(s)) => {
            schema::enum_values(name).and_then(|v| v.first()) == Some(&&**s)
        }
        _ => false,
    }
}
