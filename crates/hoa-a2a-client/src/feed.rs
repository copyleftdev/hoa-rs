//! The event feed of a streaming call (RFC-0008, HOA-024).
//!
//! Every SSE event reaches the consumer, in the order received, never merged or dropped. A2A
//! events carry no sequence number (§3.1.2), so a duplicate is detectable only as data identical
//! to an earlier event's, and an out-of-order event only as a break of the stream rules. Each
//! [`Delivery`] reports both, and the feed never acts on them. Equals
//! `tools/ref/a2a_client.py` `Feed`, held by `tools/a2a_diff.py`.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use hoa_a2a_types::lifecycle::Clause;
use hoa_a2a_types::stream::{self, StreamCheck, StreamItem};
use hoa_a2a_types::wire::{A2aObject, WireCode};
use hoa_codec::sse::{Event, SseDecoder, SseLimits, StreamError};
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};

/// Bounds for one feed. None has a default (RFC-0012).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedLimits {
    /// SSE framing bounds.
    pub sse: SseLimits,
    /// Bounds for decoding each event's JSON.
    pub json: ResourceLimits,
    /// The most events one feed takes; each is kept to report later duplicates.
    pub max_events: NonZeroUsize,
}

/// What is wrong with one event. Names equal the reference's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Not a JSON object the decoder accepts, or one with neither `error` nor `result`.
    EnvelopeInvalid,
    /// A JSON-RPC `error`.
    RemoteError,
    /// A `result` that is not a valid StreamResponse.
    Wire(WireCode),
    /// A task state that is not one of the proto's values.
    UnknownState,
    /// A stream rule the event breaks, or one an earlier event broke.
    Stream(Clause),
}

impl Problem {
    /// The reference's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EnvelopeInvalid => "envelope_invalid",
            Self::RemoteError => "remote_error",
            Self::Wire(code) => code.name(),
            Self::UnknownState => "unknown_state",
            Self::Stream(clause) => clause.diagnostic(),
        }
    }
}

/// One event, as delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    /// Its position in the stream, from 0.
    pub index: usize,
    /// Its data, exactly as received.
    pub data: Box<str>,
    /// The first earlier event with identical data, if any.
    pub duplicate_of: Option<usize>,
    /// The first problem that applies, if any.
    pub problem: Option<Problem>,
}

/// Why a feed stopped taking bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedError {
    /// The SSE framing broke a bound.
    Sse(StreamError),
    /// More than `max_events` events arrived.
    TooManyEvents,
}

/// Turns a stream's bytes into deliveries.
#[derive(Debug)]
pub struct EventFeed {
    decoder: SseDecoder,
    limits: FeedLimits,
    /// Each distinct event's data and the index of its first delivery. An ordered map, so finding
    /// an earlier identical event costs O(log n) comparisons, not one per earlier event (#71).
    seen: BTreeMap<Box<str>, usize>,
    /// Events delivered so far.
    delivered: usize,
    check: StreamCheck,
    refused: Option<Problem>,
}

impl EventFeed {
    /// A feed with no events yet.
    #[must_use]
    pub const fn new(limits: FeedLimits) -> Self {
        Self {
            decoder: SseDecoder::new(limits.sse),
            limits,
            seen: BTreeMap::new(),
            delivered: 0,
            check: StreamCheck::new(),
            refused: None,
        }
    }

    /// Takes the next chunk and appends a delivery for every event it completes.
    ///
    /// # Errors
    /// A framing bound, or `TooManyEvents`; the events before it are still delivered.
    pub fn feed(&mut self, chunk: &[u8], out: &mut Vec<Delivery>) -> Result<(), FeedError> {
        let mut events = Vec::new();
        let framed = self
            .decoder
            .feed(chunk, &mut events)
            .map_err(FeedError::Sse);
        for Event { data } in events {
            if self.delivered >= self.limits.max_events.get() {
                return Err(FeedError::TooManyEvents);
            }
            out.push(self.deliver(data));
        }
        framed
    }

    fn deliver(&mut self, data: Box<str>) -> Delivery {
        let index = self.delivered;
        let duplicate_of = self.seen.get(&data).copied();
        let problem = self.problem(&data);
        if duplicate_of.is_none() {
            let previous = self.seen.insert(data.clone(), index);
            debug_assert!(
                previous.is_none(),
                "a first occurrence was already recorded"
            );
        }
        self.delivered += 1;
        Delivery {
            index,
            data,
            duplicate_of,
            problem,
        }
    }

    fn problem(&mut self, data: &str) -> Option<Problem> {
        let Ok(Value::Object(envelope)) = json::decode(data.as_bytes(), self.limits.json) else {
            return Some(Problem::EnvelopeInvalid);
        };
        if non_null(&envelope, "error") {
            return Some(Problem::RemoteError);
        }
        let Some(result) = envelope.get("result").filter(|v| !matches!(v, Value::Null)) else {
            return Some(Problem::EnvelopeInvalid);
        };
        let result = match A2aObject::from_value("StreamResponse", result.clone()) {
            Ok(object) => object,
            Err(e) => return Some(Problem::Wire(e.code)),
        };
        self.rule(stream::item_of(result.document()))
    }

    fn rule(&mut self, item: Option<StreamItem>) -> Option<Problem> {
        if self.refused.is_some() {
            return self.refused;
        }
        self.refused = match item {
            None => Some(Problem::UnknownState),
            Some(item) => self.check.push(item).err().map(Problem::Stream),
        };
        self.refused
    }
}

fn non_null(object: &Object, key: &str) -> bool {
    object.get(key).is_some_and(|v| !matches!(v, Value::Null))
}
