//! A2A version negotiation (RFC-0007, HOA-019).
//!
//! HOA speaks A2A 1.0 only (OQ-05, default). Versions are Major.Minor on the wire (§3.6); a
//! card's `protocolVersion` may carry a patch number, which is ignored when matching.

use hoa_a2a_types::wire::A2aObject;
use hoa_core::json::{Object, Value};

/// The version HOA sends and accepts.
pub const VERSION: &str = "1.0";

/// The request header that carries it (§3.6.1).
pub const VERSION_HEADER: &str = "A2A-Version";

/// A protocol binding an Agent Card interface declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// `JSONRPC`.
    JsonRpc,
    /// `HTTP+JSON`.
    HttpJson,
    /// `GRPC`.
    Grpc,
}

impl Binding {
    /// The name the card uses.
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::JsonRpc => "JSONRPC",
            Self::HttpJson => "HTTP+JSON",
            Self::Grpc => "GRPC",
        }
    }
}

/// Whether `version` names Major.Minor 1.0, with or without a patch number.
#[must_use]
pub fn is_1_0(version: &str) -> bool {
    hoa_a2a_types::operations::is_version_1_0(version)
}

/// A field's value under its JSON name or its proto name, if present and not null.
pub(crate) fn present<'a>(object: &'a Object, json: &str, proto: &str) -> Option<&'a Value> {
    let get = |key| object.get(key).filter(|v| !matches!(v, Value::Null));
    get(json).or_else(|| get(proto))
}

/// The URL of the first interface in the card's `supportedInterfaces` that declares `binding`
/// at version 1.0; `None` when there is none, or when `card` is not an `AgentCard`.
#[must_use]
pub fn select_interface(card: &A2aObject, binding: Binding) -> Option<&str> {
    let Value::Object(document) = card.document() else {
        return None;
    };
    if card.message() != "AgentCard" {
        return None;
    }
    let Some(Value::Array(interfaces)) =
        present(document, "supportedInterfaces", "supported_interfaces")
    else {
        return None;
    };
    interfaces.iter().find_map(|iface| {
        let Value::Object(iface) = iface else {
            return None;
        };
        let got = present(iface, "protocolBinding", "protocol_binding");
        let version = present(iface, "protocolVersion", "protocol_version");
        let fits = matches!(got, Some(Value::String(b)) if **b == *binding.wire())
            && matches!(version, Some(Value::String(v)) if is_1_0(v));
        match (fits, present(iface, "url", "url")) {
            (true, Some(Value::String(url))) => Some(&**url),
            _ => None,
        }
    })
}
