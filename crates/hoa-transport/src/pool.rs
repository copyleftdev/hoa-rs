//! The connection pool's bookkeeping (RFC-0009, HOA-025). A connection is reused only for the
//! same scheme, host, port, TLS configuration and credential scope.
//!
//! Like the executor it is a deterministic state machine: the caller passes the tick, opens the
//! socket a [`Lease`] asks for, and reports how each use ended. Every limit is the consumer's.

use alloc::string::String;
use alloc::vec::Vec;
use core::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

use crate::executor::Tick;

/// The URL scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scheme {
    /// Plain HTTP.
    Http,
    /// HTTP over TLS.
    Https,
}

/// A TLS configuration, named by the consumer. Two different configurations never share a
/// connection, even to the same host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TlsProfile(pub u32);

/// A credential scope, named by the consumer: requests under different credentials never share
/// a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CredentialScope(pub u32);

/// Everything that decides whether a connection may be reused.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PoolKey {
    /// The scheme.
    pub scheme: Scheme,
    /// The host, as the consumer wrote it.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The TLS configuration.
    pub tls: TlsProfile,
    /// The credential scope.
    pub credential: CredentialScope,
}

impl PoolKey {
    /// Whether a connection opened for `self` may carry a request for `other`. Every field
    /// counts; none is a hint.
    #[must_use]
    pub fn reusable_for(&self, other: &Self) -> bool {
        self.scheme == other.scheme
            && self.host == other.host
            && self.port == other.port
            && self.tls == other.tls
            && self.credential == other.credential
    }
}

/// Pool bounds. None has a default (RFC-0012, OQ-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolConfig {
    /// Open connections per key.
    pub max_per_key: NonZeroUsize,
    /// Requests in flight on one connection (1 for HTTP/1.1).
    pub max_in_flight: NonZeroU32,
    /// Ticks an unused connection stays open.
    pub idle_expiry: NonZeroU64,
    /// Open connections in all; the table is allocated once at this size.
    pub max_connections: NonZeroUsize,
}

/// A connection, by its slot in the pool table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConnId(usize);

impl ConnId {
    /// The slot.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// A use of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    /// Which connection.
    pub conn: ConnId,
    /// Whether the caller must open it first.
    pub fresh: bool,
}

/// Why the pool gave no lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolError {
    /// Every connection for this key is busy and the key, or the table, is at its limit. The
    /// caller waits or refuses; the pool never opens past a bound.
    Saturated,
    /// The lease names no open connection.
    UnknownLease,
}

/// Why a connection was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// Unused for `idle_expiry` ticks.
    Idle,
    /// A use ended in a way that leaves it unfit (an error, a reset, an unread body). It takes
    /// no new request from then on, and closes when its last one returns.
    Unfit,
}

#[derive(Clone, Debug)]
struct Conn {
    key: PoolKey,
    in_flight: u32,
    idle_since: Option<Tick>,
    open: bool,
    fit: bool,
}

/// The pool.
#[derive(Debug)]
pub struct Pool {
    config: PoolConfig,
    conns: Vec<Conn>,
}

mod ops;
