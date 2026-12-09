//! Timeout classes (RFC-0009, HOA-026): connect, TLS, response header, total and stream idle.
//! Each is the consumer's to set, and each fires on the caller's clock at its configured
//! instant: [`Timer::deadline`] says when, so a driver never needs to poll between.
//!
//! Stream idle is measured from the last dispatched event. A keep-alive comment does not reset
//! it, so a peer that sends only comments cannot hold a request open past the limit.

use core::num::NonZeroU64;

use crate::executor::Tick;

/// A timeout class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutClass {
    /// Opening the connection.
    Connect,
    /// The TLS handshake.
    Tls,
    /// From the request written to the response headers.
    ResponseHeader,
    /// The whole exchange.
    Total,
    /// Between two dispatched stream events.
    StreamIdle,
}

impl TimeoutClass {
    /// The name used in traces.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::ResponseHeader => "response_header",
            Self::Total => "total",
            Self::StreamIdle => "stream_idle",
        }
    }
}

/// The limits, in ticks. None has a default (RFC-0012, OQ-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// Connect.
    pub connect: NonZeroU64,
    /// TLS handshake.
    pub tls: NonZeroU64,
    /// Response headers.
    pub response_header: NonZeroU64,
    /// The whole exchange.
    pub total: NonZeroU64,
    /// Between stream events.
    pub stream_idle: NonZeroU64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Connecting,
    Handshaking,
    AwaitingHeaders,
    Streaming,
    Done,
}

/// The timers of one exchange.
#[derive(Clone, Copy, Debug)]
pub struct Timer {
    limits: Timeouts,
    started: Tick,
    stage: Stage,
    since: Tick,
}

impl Timer {
    /// An exchange starting to connect at `now`.
    #[must_use]
    pub const fn start(limits: Timeouts, now: Tick) -> Self {
        Self {
            limits,
            started: now,
            stage: Stage::Connecting,
            since: now,
        }
    }

    /// The connection opened; `tls` says whether a handshake follows.
    pub const fn connected(&mut self, now: Tick, tls: bool) {
        self.stage = if tls {
            Stage::Handshaking
        } else {
            Stage::AwaitingHeaders
        };
        self.since = now;
    }

    /// The handshake finished and the request was written.
    pub const fn handshaken(&mut self, now: Tick) {
        self.stage = Stage::AwaitingHeaders;
        self.since = now;
    }

    /// The response headers arrived; the body or stream begins.
    pub const fn headers(&mut self, now: Tick) {
        self.stage = Stage::Streaming;
        self.since = now;
    }

    /// A stream event was dispatched.
    pub const fn event(&mut self, now: Tick) {
        if matches!(self.stage, Stage::Streaming) {
            self.since = now;
        }
    }

    /// A keep-alive comment arrived. It proves the peer is there, not that it is progressing,
    /// so it resets nothing.
    pub const fn comment(&mut self, _now: Tick) {}

    /// The exchange ended; no timer fires after this.
    pub const fn finish(&mut self) {
        self.stage = Stage::Done;
    }

    /// The next instant a timer fires, and its class.
    #[must_use]
    pub const fn deadline(&self) -> Option<(Tick, TimeoutClass)> {
        let (limit, class) = match self.stage {
            Stage::Connecting => (self.limits.connect, TimeoutClass::Connect),
            Stage::Handshaking => (self.limits.tls, TimeoutClass::Tls),
            Stage::AwaitingHeaders => (self.limits.response_header, TimeoutClass::ResponseHeader),
            Stage::Streaming => (self.limits.stream_idle, TimeoutClass::StreamIdle),
            Stage::Done => return None,
        };
        let stage_at = self.since.saturating_add(limit.get());
        let total_at = self.started.saturating_add(self.limits.total.get());
        if total_at < stage_at {
            Some((total_at, TimeoutClass::Total))
        } else {
            Some((stage_at, class))
        }
    }

    /// The class that has fired by `now`, if any.
    #[must_use]
    pub const fn expired(&self, now: Tick) -> Option<TimeoutClass> {
        match self.deadline() {
            Some((at, class)) if now >= at => Some(class),
            _ => None,
        }
    }
}
