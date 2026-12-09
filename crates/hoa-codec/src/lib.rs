//! Bounded, incremental decoding and encoding: the SSE decoder and payload types (RFC-0004,
//! RFC-0010). Whole-document strict JSON is `hoa_core::json`, since both type crates need it
//! (RFC-0002).
//!
//! # Example
//!
//! The SSE decoder yields the same events however the bytes are split, and refuses what exceeds
//! its bounds instead of growing. HOA ships no default bounds (OQ-09); these are for the example.
//!
//! ```
//! use hoa_codec::sse::{SseDecoder, SseLimits};
//!
//! let limits = SseLimits { max_event_bytes: 1024, max_stream_buffer_bytes: 1024 };
//! let mut decoder = SseDecoder::new(limits);
//! let mut events = Vec::new();
//! // One event, cut inside its data line and between CR and LF.
//! for chunk in [&b"data: hel"[..], b"lo\r", b"\n\r\n"] {
//!     decoder.feed(chunk, &mut events)?;
//! }
//! assert_eq!(events.len(), 1);
//! assert_eq!(&*events[0].data, "hello");
//! # Ok::<(), hoa_codec::sse::StreamError>(())
//! ```

#![forbid(unsafe_code)]

pub mod sse;
