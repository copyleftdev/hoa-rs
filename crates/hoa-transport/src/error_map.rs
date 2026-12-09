//! The pinned error map (RFC-0013, HOA-035): every upstream error maps to exactly one HOA error
//! kind, keeps its raw code, and states the certainty it proves and whether it may be resent.
//!
//! Each row mirrors `specs/errors.toml` in the same order. `tools/rust_diff.py` compares this
//! table with that file row by row, so the two cannot drift.

use hoa_core::{ErrorKind, ExecutionCertainty, ResponseEvidence};

/// Where an error code comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// An A2A error returned as a JSON-RPC error code (A2A §5.4).
    A2a,
    /// A JSON-RPC 2.0 standard error.
    JsonRpc,
    /// An HTTP status from an A2A server outside the JSON-RPC body.
    A2aHttp,
    /// A Jev HTTP status.
    Jev,
}

impl Source {
    /// The name used in `specs/errors.toml`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::A2a => "a2a",
            Self::JsonRpc => "jsonrpc",
            Self::A2aHttp => "a2a-http",
            Self::Jev => "jev",
        }
    }
}

/// An upstream error code as received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawCode {
    /// A JSON-RPC error code.
    JsonRpc(i32),
    /// An HTTP status.
    Http(u16),
}

/// Whether the retry classifier may resend after this error (RFC-0013).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryClass {
    /// Never resent.
    Never,
    /// Always eligible: the peer documents that it did not act.
    Eligible,
    /// Resent only for an idempotent operation or one the consumer opted into.
    Policy,
}

impl RetryClass {
    /// The name used in `specs/errors.toml`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Eligible => "eligible",
            Self::Policy => "policy",
        }
    }
}

/// What a row matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// Exactly this JSON-RPC code.
    JsonRpc(i32),
    /// Exactly this HTTP status.
    Http(u16),
    /// A JSON-RPC code, or this HTTP status as the A2A HTTP binding sends it.
    JsonRpcOrHttp(i32, u16),
    /// Any HTTP status from 500 to 599 not matched by an earlier row.
    Http5xx,
}

/// One row of the error map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorRow {
    /// Where the code comes from.
    pub source: Source,
    /// The upstream name.
    pub name: &'static str,
    /// The code or codes it matches.
    pub matches: Match,
    /// The HOA error kind.
    pub kind: ErrorKind,
    /// What a decoded error of this row proves about execution.
    pub certainty: ExecutionCertainty,
    /// Whether it may be resent.
    pub retry: RetryClass,
}

const fn row(
    source: Source,
    name: &'static str,
    matches: Match,
    kind: ErrorKind,
    certainty: ExecutionCertainty,
    retry: RetryClass,
) -> ErrorRow {
    ErrorRow {
        source,
        name,
        matches,
        kind,
        certainty,
        retry,
    }
}

use ErrorKind::{Authentication, RateLimited, Remote, UnsupportedVersion};
use ExecutionCertainty::{RemoteRejected as Rejected, Unknown};
use Match::{Http, Http5xx, JsonRpc, JsonRpcOrHttp};
use RetryClass::{Eligible, Never, Policy};
use Source::{A2a, A2aHttp, Jev, JsonRpc as Rpc};

/// The error map, in the order of `specs/errors.toml`. Lookup takes the first matching row.
pub const ROWS: [ErrorRow; 26] = [
    row(
        A2a,
        "TaskNotFoundError",
        JsonRpcOrHttp(-32001, 404),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "TaskNotCancelableError",
        JsonRpcOrHttp(-32002, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "PushNotificationNotSupportedError",
        JsonRpcOrHttp(-32003, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "UnsupportedOperationError",
        JsonRpcOrHttp(-32004, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "ContentTypeNotSupportedError",
        JsonRpcOrHttp(-32005, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "InvalidAgentResponseError",
        JsonRpcOrHttp(-32006, 500),
        Remote,
        Unknown,
        Policy,
    ),
    row(
        A2a,
        "ExtendedAgentCardNotConfiguredError",
        JsonRpcOrHttp(-32007, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "ExtensionSupportRequiredError",
        JsonRpcOrHttp(-32008, 400),
        Remote,
        Rejected,
        Never,
    ),
    row(
        A2a,
        "VersionNotSupportedError",
        JsonRpcOrHttp(-32009, 400),
        UnsupportedVersion,
        Rejected,
        Never,
    ),
    row(
        Rpc,
        "JSONParseError",
        JsonRpc(-32700),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Rpc,
        "InvalidRequestError",
        JsonRpc(-32600),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Rpc,
        "MethodNotFoundError",
        JsonRpc(-32601),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Rpc,
        "InvalidParamsError",
        JsonRpc(-32602),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Rpc,
        "InternalError",
        JsonRpc(-32603),
        Remote,
        Unknown,
        Policy,
    ),
    row(
        A2aHttp,
        "Unauthorized",
        Http(401),
        Authentication,
        Rejected,
        Never,
    ),
    row(
        A2aHttp,
        "Forbidden",
        Http(403),
        Authentication,
        Rejected,
        Never,
    ),
    row(
        A2aHttp,
        "ServiceUnavailable",
        Http(503),
        Remote,
        Unknown,
        Policy,
    ),
    row(Jev, "BadRequest", Http(400), Remote, Rejected, Never),
    row(
        Jev,
        "Unauthorized",
        Http(401),
        Authentication,
        Rejected,
        Never,
    ),
    row(Jev, "PaymentRequired", Http(402), Remote, Rejected, Never),
    row(Jev, "PayloadTooLarge", Http(413), Remote, Rejected, Never),
    row(
        Jev,
        "UnsupportedMediaType",
        Http(415),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Jev,
        "UnprocessableEntity",
        Http(422),
        Remote,
        Rejected,
        Never,
    ),
    row(
        Jev,
        "TooManyRequests",
        Http(429),
        RateLimited,
        Rejected,
        Eligible,
    ),
    row(
        Jev,
        "Overloaded",
        Http(529),
        RateLimited,
        Rejected,
        Eligible,
    ),
    row(Jev, "ServerError", Http5xx, Remote, Unknown, Policy),
];

const fn matches(m: Match, code: RawCode) -> bool {
    match (m, code) {
        (JsonRpc(a) | JsonRpcOrHttp(a, _), RawCode::JsonRpc(b)) => a == b,
        (Http(a) | JsonRpcOrHttp(_, a), RawCode::Http(b)) => a == b,
        (Http5xx, RawCode::Http(b)) => b >= 500 && b <= 599,
        _ => false,
    }
}

/// The first row of `source` that matches `code`, as `tools/ref/errors.py` `lookup` finds it.
#[must_use]
pub fn lookup(source: Source, code: RawCode) -> Option<&'static ErrorRow> {
    ROWS.iter()
        .find(|r| r.source == source && matches(r.matches, code))
}

/// An upstream error mapped to HOA: its kind, and the raw code exactly as received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappedError {
    /// The HOA error kind; `Remote` for a code the map does not list.
    pub kind: ErrorKind,
    /// The code as received.
    pub raw: RawCode,
}

/// Maps an upstream error. A code the map does not list becomes `Remote`, never success.
#[must_use]
pub fn to_error(source: Source, code: RawCode) -> MappedError {
    let kind = lookup(source, code).map_or(Remote, |r| r.kind);
    MappedError { kind, raw: code }
}

/// What a decoded Jev response with this status proves (RFC-0011). A 200 is a decoded success;
/// an error proves rejection only where its row says so (an undocumented 5xx proves nothing).
#[must_use]
pub fn jev_evidence(status: u16) -> ResponseEvidence {
    if status == 200 {
        return ResponseEvidence::DecodedOk;
    }
    match lookup(Jev, RawCode::Http(status)) {
        Some(r) if r.certainty == ExecutionCertainty::RemoteRejected => {
            ResponseEvidence::DecodedError
        }
        _ => ResponseEvidence::None,
    }
}
