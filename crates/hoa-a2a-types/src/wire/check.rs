//! Depth-first validation with an explicit stack, in the reference's order: an object's
//! duplicate names, then its oneof groups, then its required fields, then each member in wire
//! order.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hoa_core::json::{Object, Value};

use super::{WireCode, WireError};
use crate::schema::{self, Field, Kind, Label, Message};

mod scalar;

enum Task<'a> {
    Message(&'static Message, &'a Value, String),
    Field(&'static Field, &'a Value, String),
    Item(&'static Field, &'a Value, String),
}

fn refuse(code: WireCode, path: String) -> WireError {
    WireError { code, path }
}

/// Validates `document` as `message`.
pub(super) fn validate(message: &'static Message, document: &Value) -> Result<(), WireError> {
    let mut stack = alloc::vec![Task::Message(message, document, String::new())];
    while let Some(task) = stack.pop() {
        let mut children = step(task)?;
        children.reverse();
        stack.append(&mut children);
    }
    Ok(())
}

fn non_null(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !matches!(v, Value::Null))
}

fn present<'a>(object: &'a Object, field: &Field) -> Option<&'a Value> {
    non_null(object.get(field.json)).or_else(|| non_null(object.get(field.name)))
}

fn object_checks<'a>(
    message: &'static Message,
    object: &'a Object,
    path: &str,
) -> Result<Vec<Task<'a>>, WireError> {
    for field in message.fields {
        let both = non_null(object.get(field.json)).is_some()
            && non_null(object.get(field.name)).is_some();
        if field.json != field.name && both {
            return Err(refuse(
                WireCode::DuplicateField,
                format!("{path}/{}", field.json),
            ));
        }
    }
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for field in message.fields {
        let Some(group) = field.oneof else { continue };
        if present(object, field).is_none() {
            continue;
        }
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => groups.push((group, 1)),
        }
    }
    if let Some((group, _)) = groups.iter().find(|(_, count)| *count > 1) {
        return Err(refuse(WireCode::OneofConflict, format!("{path}/{group}")));
    }
    if let Some(field) = message
        .fields
        .iter()
        .find(|f| f.required && present(object, f).is_none())
    {
        return Err(refuse(
            WireCode::RequiredMissing,
            format!("{path}/{}", field.json),
        ));
    }
    let mut children = Vec::new();
    for (key, value) in object.iter() {
        let field = message
            .fields
            .iter()
            .find(|f| key == f.json || key == f.name);
        if let (Some(field), Some(value)) = (field, non_null(Some(value))) {
            children.push(Task::Field(field, value, format!("{path}/{key}")));
        }
    }
    Ok(children)
}

fn step(task: Task<'_>) -> Result<Vec<Task<'_>>, WireError> {
    let (field, value, path, whole) = match task {
        Task::Message(message, value, path) => {
            let Value::Object(object) = value else {
                let path = if path.is_empty() {
                    String::from("/")
                } else {
                    path
                };
                return Err(refuse(WireCode::WrongType, path));
            };
            return object_checks(message, object, &path);
        }
        Task::Field(field, value, path) => (field, value, path, true),
        Task::Item(field, value, path) => (field, value, path, false),
    };
    match (whole, field.label, value) {
        (true, Label::Repeated, Value::Array(items)) => Ok(items
            .iter()
            .enumerate()
            .map(|(i, v)| Task::Item(field, v, format!("{path}/{i}")))
            .collect()),
        (true, Label::Map, Value::Object(entries)) => Ok(entries
            .iter()
            .map(|(k, v)| Task::Item(field, v, format!("{path}/{k}")))
            .collect()),
        (true, Label::Repeated | Label::Map, _) => Err(refuse(WireCode::WrongType, path)),
        _ => one(field, value, path),
    }
}

fn one<'a>(
    field: &'static Field,
    value: &'a Value,
    path: String,
) -> Result<Vec<Task<'a>>, WireError> {
    if let Kind::Message(name) = field.kind {
        let message =
            schema::message(name).ok_or_else(|| refuse(WireCode::UnknownMessage, path.clone()))?;
        return Ok(alloc::vec![Task::Message(message, value, path)]);
    }
    match scalar::check(field.kind, value) {
        Ok(()) => Ok(Vec::new()),
        Err(code) => Err(refuse(code, path)),
    }
}
