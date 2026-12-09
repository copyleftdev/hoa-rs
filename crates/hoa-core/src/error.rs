//! Error kinds (RFC-0013, HOA-035). Every upstream error maps to exactly one kind; the raw code
//! travels with it. The names are bound to `specs/errors.toml` by a test.

use core::fmt;

/// The kind of an HOA error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ErrorKind {
    /// A value or document broke a contract rule before anything was sent.
    Validation,
    /// Bytes could not be encoded or decoded.
    Serialization,
    /// The peer broke the wire protocol.
    Protocol,
    /// The connection failed.
    Transport,
    /// The credentials were refused.
    Authentication,
    /// A local bound was reached (permits, bytes, depth, events).
    ResourceExhausted,
    /// The remote asked us to slow down.
    RateLimited,
    /// The caller's deadline passed.
    DeadlineExceeded,
    /// The caller cancelled.
    Cancelled,
    /// The peer speaks a protocol version HOA does not.
    UnsupportedVersion,
    /// The remote returned a well-formed error.
    Remote,
}

impl ErrorKind {
    /// Every kind, in the order of `specs/errors.toml`.
    pub const ALL: [Self; 11] = [
        Self::Validation,
        Self::Serialization,
        Self::Protocol,
        Self::Transport,
        Self::Authentication,
        Self::ResourceExhausted,
        Self::RateLimited,
        Self::DeadlineExceeded,
        Self::Cancelled,
        Self::UnsupportedVersion,
        Self::Remote,
    ];

    /// The name used in specs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Validation => "Validation",
            Self::Serialization => "Serialization",
            Self::Protocol => "Protocol",
            Self::Transport => "Transport",
            Self::Authentication => "Authentication",
            Self::ResourceExhausted => "ResourceExhausted",
            Self::RateLimited => "RateLimited",
            Self::DeadlineExceeded => "DeadlineExceeded",
            Self::Cancelled => "Cancelled",
            Self::UnsupportedVersion => "UnsupportedVersion",
            Self::Remote => "Remote",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_equal_the_error_map_in_order() {
        let spec = include_str!("../../../specs/errors.toml");
        let (_, rest) = spec.split_once("kinds = [").unwrap();
        let (list, _) = rest.split_once(']').unwrap();
        let names: Vec<&str> = list
            .split(',')
            .map(|s| s.trim().trim_matches('"'))
            .filter(|s| !s.is_empty())
            .collect();
        let ours: Vec<&str> = ErrorKind::ALL.iter().map(|k| k.name()).collect();
        assert_eq!(ours, names);
    }
}
