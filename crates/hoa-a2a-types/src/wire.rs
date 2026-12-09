//! A2A wire objects: validated against the derived schema, encoded back unchanged (HOA-018).
//!
//! [`A2aObject`] keeps the decoded document whole. Validation follows the protobuf JSON mapping
//! and the proto's `REQUIRED` fields and oneof groups; a member no field names is kept, never
//! refused. Encoding writes the document back with members in wire order and numbers as their
//! wire text, adding nothing. Equals `tools/ref/a2a_wire.py`, held by `tools/a2a_diff.py`.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use hoa_core::ResourceLimits;
use hoa_core::json::{self, DecodeError, Value};

use crate::schema::{self, Message};

mod check;

/// Why a document is not a valid A2A object. Names equal the reference's codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireCode {
    /// The bytes are not an acceptable JSON document.
    Json(json::DecodeCode),
    /// The schema has no message of that name.
    UnknownMessage,
    /// A value has the wrong JSON type for its field.
    WrongType,
    /// A field appears under both its JSON name and its proto name.
    DuplicateField,
    /// More than one member of a oneof group is set.
    OneofConflict,
    /// A `REQUIRED` field is absent or null.
    RequiredMissing,
    /// An integer is not integral, not decimal, or out of range.
    BadInteger,
    /// Bytes are not base64.
    BadBase64,
    /// An enum value is neither a value name nor an int32.
    BadEnum,
    /// A timestamp is not RFC 3339.
    BadTimestamp,
}

impl WireCode {
    /// The reference's code.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Json(code) => code.name(),
            Self::UnknownMessage => "unknown_message",
            Self::WrongType => "wrong_type",
            Self::DuplicateField => "duplicate_field",
            Self::OneofConflict => "oneof_conflict",
            Self::RequiredMissing => "required_missing",
            Self::BadInteger => "bad_integer",
            Self::BadBase64 => "bad_base64",
            Self::BadEnum => "bad_enum",
            Self::BadTimestamp => "bad_timestamp",
        }
    }
}

/// A refusal and where it was found, as a path of member names and array indexes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireError {
    /// What was wrong.
    pub code: WireCode,
    /// `/`-separated path from the document root; `/` for the root itself.
    pub path: String,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.code.name(), self.path)
    }
}

impl From<DecodeError> for WireError {
    fn from(e: DecodeError) -> Self {
        Self {
            code: WireCode::Json(e.code),
            path: String::from("/"),
        }
    }
}

/// A validated A2A object: its message and the document exactly as decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct A2aObject {
    message: &'static Message,
    document: Value,
}

impl A2aObject {
    /// Decodes `raw` and validates it as the message named `message`.
    ///
    /// # Errors
    /// The JSON refusal, or the first schema refusal in depth-first wire order.
    pub fn decode(message: &str, raw: &[u8], limits: ResourceLimits) -> Result<Self, WireError> {
        let document = json::decode(raw, limits)?;
        Self::from_value(message, document)
    }

    /// Validates an already decoded document as the message named `message`.
    ///
    /// # Errors
    /// `UnknownMessage`, or the first schema refusal in depth-first wire order.
    pub fn from_value(message: &str, document: Value) -> Result<Self, WireError> {
        let message = schema::message(message).ok_or_else(|| WireError {
            code: WireCode::UnknownMessage,
            path: String::from("/"),
        })?;
        check::validate(message, &document)?;
        Ok(Self { message, document })
    }

    /// The compact JSON text: members in wire order, numbers as received, nothing added.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        json::encode(&self.document)
    }

    /// The message's proto name.
    #[must_use]
    pub const fn message(&self) -> &'static str {
        self.message.name
    }

    /// The document exactly as decoded, every member kept.
    #[must_use]
    pub const fn document(&self) -> &Value {
        &self.document
    }
}
