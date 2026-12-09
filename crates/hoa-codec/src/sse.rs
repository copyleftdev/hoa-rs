//! Incremental, bounded SSE decoding (RFC-0010; HOA-027, HOA-028).
//!
//! Works on bytes and equals `tools/ref/sse.py` `Decoder` for every split of the same bytes:
//!
//! - lines end in CRLF, LF or CR; a CR that ends a chunk is held until the next byte shows
//!   whether LF follows;
//! - `data` lines join with LF; a blank line dispatches an event if any `data` line was seen;
//!   comments and other fields are ignored;
//! - UTF-8 is validated per event, so a split inside a multi-byte sequence changes nothing;
//! - one leading UTF-8 BOM is dropped, even split across chunks (F-16); an empty chunk changes
//!   nothing.
//!
//! An event past `max_event_bytes`, or a partial line past `max_stream_buffer_bytes` once a
//! chunk is consumed, ends the stream: nothing is truncated and delivered. After an error the
//! decoder refuses every further chunk.

use core::fmt;

const BOM: &[u8] = b"\xef\xbb\xbf";

/// Bounds for one stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SseLimits {
    /// Largest event: the sum of its data values plus one per joining LF.
    pub max_event_bytes: usize,
    /// Largest unfinished line held between chunks.
    pub max_stream_buffer_bytes: usize,
}

/// Why a stream ended. Names equal the reference's codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamCode {
    /// An event passed `max_event_bytes` (`ResourceExhausted`).
    EventTooLarge,
    /// The unfinished line passed `max_stream_buffer_bytes` (`ResourceExhausted`).
    StreamBufferExhausted,
    /// An event's data is not UTF-8 (`Protocol`).
    InvalidUtf8,
    /// A chunk was fed after the stream had already failed.
    AlreadyFailed,
}

impl StreamCode {
    /// The reference's code.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EventTooLarge => "event_too_large",
            Self::StreamBufferExhausted => "stream_buffer_exhausted",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::AlreadyFailed => "already_failed",
        }
    }
}

/// A stream failure: its code and the size or offset that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamError {
    /// What was wrong.
    pub code: StreamCode,
    /// The event size, buffer size, or invalid byte offset.
    pub detail: usize,
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.code.name(), self.detail)
    }
}

impl core::error::Error for StreamError {}

/// One dispatched event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// The data lines joined with LF.
    pub data: Box<str>,
}

/// An incremental decoder. Feed chunks in order; events come out as they complete.
#[derive(Debug)]
pub struct SseDecoder {
    limits: SseLimits,
    line: Vec<u8>,
    data: Vec<u8>,
    has_data: bool,
    pending_cr: bool,
    head: Vec<u8>,
    at_start: bool,
    failed: bool,
}

impl SseDecoder {
    /// A decoder at the start of a stream.
    #[must_use]
    pub const fn new(limits: SseLimits) -> Self {
        Self {
            limits,
            line: Vec::new(),
            data: Vec::new(),
            has_data: false,
            pending_cr: false,
            head: Vec::new(),
            at_start: true,
            failed: false,
        }
    }

    /// Consume one chunk, appending every event it completes to `out`.
    ///
    /// # Errors
    /// The first limit or UTF-8 failure. The stream is over: events this chunk completed
    /// before the failure are not delivered, and every later call fails with
    /// [`StreamCode::AlreadyFailed`].
    pub fn feed(&mut self, chunk: &[u8], out: &mut Vec<Event>) -> Result<(), StreamError> {
        if self.failed {
            return Err(StreamError {
                code: StreamCode::AlreadyFailed,
                detail: 0,
            });
        }
        let mut events = Vec::new();
        let result = self.feed_inner(chunk, &mut events);
        match result {
            Ok(()) => out.append(&mut events),
            Err(_) => self.failed = true,
        }
        result
    }

    fn feed_inner(&mut self, chunk: &[u8], out: &mut Vec<Event>) -> Result<(), StreamError> {
        let held;
        let mut bytes = chunk;
        if self.at_start {
            held = self.strip_bom(chunk);
            bytes = &held;
        }
        if bytes.is_empty() {
            return Ok(());
        }
        if core::mem::take(&mut self.pending_cr) && bytes.first() == Some(&b'\n') {
            bytes = bytes.get(1..).unwrap_or_default();
        }
        let mut start = 0;
        let mut index = 0;
        while index < bytes.len() {
            let byte = bytes.get(index).copied().unwrap_or_default();
            if byte == b'\n' || byte == b'\r' {
                self.end_line(bytes.get(start..index).unwrap_or_default(), out)?;
                if byte == b'\r' {
                    match bytes.get(index + 1) {
                        None => self.pending_cr = true,
                        Some(b'\n') => index += 1,
                        Some(_) => {}
                    }
                }
                start = index + 1;
            }
            index += 1;
        }
        self.line
            .extend_from_slice(bytes.get(start..).unwrap_or_default());
        if self.line.len() > self.limits.max_stream_buffer_bytes {
            return Err(StreamError {
                code: StreamCode::StreamBufferExhausted,
                detail: self.line.len(),
            });
        }
        Ok(())
    }

    /// Hold the first bytes until three are known; drop them if they are a BOM.
    fn strip_bom(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.head.extend_from_slice(chunk);
        if self.head.len() < BOM.len() && BOM.starts_with(&self.head) {
            return Vec::new();
        }
        self.at_start = false;
        let head = core::mem::take(&mut self.head);
        match head.strip_prefix(BOM) {
            Some(rest) => rest.to_vec(),
            None => head,
        }
    }

    /// Finish one line: `tail` is its part in the current chunk, after any held bytes.
    fn end_line(&mut self, tail: &[u8], out: &mut Vec<Event>) -> Result<(), StreamError> {
        if self.line.is_empty() {
            return self.field(tail, out);
        }
        let mut line = core::mem::take(&mut self.line);
        line.extend_from_slice(tail);
        self.field(&line, out)
    }

    fn field(&mut self, line: &[u8], out: &mut Vec<Event>) -> Result<(), StreamError> {
        if line.is_empty() {
            return self.dispatch(out);
        }
        if line.first() == Some(&b':') {
            return Ok(());
        }
        let (name, value) = match line.iter().position(|&b| b == b':') {
            Some(colon) => (
                line.get(..colon).unwrap_or_default(),
                line.get(colon + 1..).unwrap_or_default(),
            ),
            None => (line, &[][..]),
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        if name != b"data" {
            return Ok(());
        }
        let size = self.data.len() + value.len() + usize::from(self.has_data);
        if size > self.limits.max_event_bytes {
            return Err(StreamError {
                code: StreamCode::EventTooLarge,
                detail: size,
            });
        }
        if self.has_data {
            self.data.push(b'\n');
        }
        self.data.extend_from_slice(value);
        self.has_data = true;
        Ok(())
    }

    fn dispatch(&mut self, out: &mut Vec<Event>) -> Result<(), StreamError> {
        if !core::mem::take(&mut self.has_data) {
            return Ok(());
        }
        let data = core::mem::take(&mut self.data);
        match String::from_utf8(data) {
            Ok(text) => {
                out.push(Event {
                    data: text.into_boxed_str(),
                });
                Ok(())
            }
            Err(error) => Err(StreamError {
                code: StreamCode::InvalidUtf8,
                detail: error.utf8_error().valid_up_to(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: SseLimits = SseLimits {
        max_event_bytes: 8,
        max_stream_buffer_bytes: 16,
    };

    fn run(chunks: &[&[u8]], limits: SseLimits) -> Result<Vec<Box<str>>, StreamCode> {
        let mut decoder = SseDecoder::new(limits);
        let mut events = Vec::new();
        for chunk in chunks {
            decoder.feed(chunk, &mut events).map_err(|e| e.code)?;
        }
        Ok(events.into_iter().map(|e| e.data).collect())
    }

    #[test]
    fn event_limit_is_inclusive_and_never_truncates() {
        assert_eq!(
            run(&[b"data: 12345678\n\n"], LIMITS).unwrap(),
            vec!["12345678".into()]
        );
        assert_eq!(
            run(&[b"data: 123456789\n\n"], LIMITS),
            Err(StreamCode::EventTooLarge)
        );
        // Two lines: 4 + 1 (joining LF) + 4 = 9 bytes.
        assert_eq!(
            run(&[b"data: 1234\ndata: 5678\n\n"], LIMITS),
            Err(StreamCode::EventTooLarge)
        );
    }

    #[test]
    fn buffer_limit_applies_to_the_unfinished_line() {
        let long: &[u8] = b": a comment of twenty bytes";
        assert_eq!(run(&[long], LIMITS), Err(StreamCode::StreamBufferExhausted));
        assert_eq!(
            run(
                &[long, b"\n"],
                SseLimits {
                    max_stream_buffer_bytes: 64,
                    ..LIMITS
                }
            )
            .unwrap()
            .len(),
            0
        );
    }

    #[test]
    fn splits_inside_utf8_and_crlf_change_nothing() {
        let whole: &[u8] = "data: é\r\ndata: x\r\n\r\n".as_bytes();
        let want = run(&[whole], LIMITS).unwrap();
        assert_eq!(want, vec!["é\nx".into()]);
        for cut in 0..=whole.len() {
            let (a, b) = whole.split_at(cut);
            assert_eq!(run(&[a, &[], b], LIMITS).unwrap(), want, "cut at {cut}");
        }
    }

    #[test]
    fn leading_bom_dropped_once_even_split() {
        let limits = SseLimits {
            max_event_bytes: 64,
            max_stream_buffer_bytes: 64,
        };
        assert_eq!(
            run(&[b"\xef", b"\xbb", b"\xbfdata: c\n\n"], limits).unwrap(),
            vec!["c".into()]
        );
        assert_eq!(
            run(&[b"\xef\xbb\xbf\xef\xbb\xbfdata: c\n\n"], limits)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn failure_is_final_and_withholds_the_chunk() {
        let mut decoder = SseDecoder::new(LIMITS);
        let mut events = Vec::new();
        let err = decoder
            .feed(b"data: ok\n\ndata: \xff\n\n", &mut events)
            .unwrap_err();
        assert_eq!(err.code, StreamCode::InvalidUtf8);
        assert!(events.is_empty());
        let again = decoder.feed(b"data: x\n\n", &mut events).unwrap_err();
        assert_eq!(again.code, StreamCode::AlreadyFailed);
    }
}
