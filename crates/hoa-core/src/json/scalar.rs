//! Strings and numbers: the two scalars with an inner grammar.

use super::{DecodeCode, DecodeError, Number, Parser};

/// Python's `json` number grammar: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?`.
fn digits_end(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() {
        match bytes.get(at) {
            Some(b'0'..=b'9') => at += 1,
            _ => break,
        }
    }
    at
}

fn hex4(bytes: &[u8]) -> Option<u32> {
    let text = core::str::from_utf8(bytes.get(..4)?).ok()?;
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

impl Parser<'_> {
    /// `NaN`, `Infinity` and `-Infinity` are refused as non-finite, as the reference's
    /// `parse_constant` does, before anything after them is read.
    pub(super) fn number(&mut self) -> Result<Number, DecodeError> {
        for constant in [&b"NaN"[..], b"Infinity", b"-Infinity"] {
            if self.rest_starts_with(constant) {
                return self.fail(DecodeCode::NonFiniteNumber);
            }
        }
        let start = self.pos;
        let mut at = start;
        if self.bytes.get(at) == Some(&b'-') {
            at += 1;
        }
        let int_end = match self.bytes.get(at) {
            Some(b'0') => at + 1,
            Some(b'1'..=b'9') => digits_end(self.bytes, at + 1),
            _ => {
                return Err(DecodeError {
                    code: DecodeCode::MalformedJson,
                    offset: at,
                });
            }
        };
        let end = self.fraction_and_exponent(int_end);
        let Some(Ok(text)) = self.bytes.get(start..end).map(core::str::from_utf8) else {
            return self.fail(DecodeCode::MalformedJson);
        };
        let Ok(value) = text.parse::<f64>() else {
            return self.fail(DecodeCode::MalformedJson);
        };
        if !value.is_finite() {
            return self.fail(DecodeCode::NonFiniteNumber);
        }
        self.pos = end;
        Ok(Number {
            value,
            text: Box::from(text),
        })
    }

    /// The optional parts are taken only when complete, as Python's regex does: `1.` and `1e`
    /// end the number at `1`, and the stray byte is then refused as malformed by the caller.
    fn fraction_and_exponent(&self, int_end: usize) -> usize {
        let mut end = int_end;
        if self.bytes.get(end) == Some(&b'.')
            && self.bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
        {
            end = digits_end(self.bytes, end + 1);
        }
        if matches!(self.bytes.get(end), Some(b'e' | b'E')) {
            let mut at = end + 1;
            if matches!(self.bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            if self.bytes.get(at).is_some_and(u8::is_ascii_digit) {
                end = digits_end(self.bytes, at);
            }
        }
        end
    }

    /// A string starting at the opening quote. Control bytes below 0x20 are refused, as
    /// Python's strict mode does; escapes are the eight of RFC 8259 plus `\u`.
    ///
    /// A lone surrogate is noted and the string is read to its end before it is refused, as the
    /// reference checks the finished string: a malformed escape later in the same string wins.
    pub(super) fn string(&mut self) -> Result<Box<str>, DecodeError> {
        self.pos += 1;
        let mut out = String::new();
        let mut lone: Option<usize> = None;
        let bound = self.bytes.len();
        for _ in 0..=bound {
            let run_start = self.pos;
            while self
                .peek()
                .is_some_and(|b| b != b'"' && b != b'\\' && b >= 0x20)
            {
                self.pos += 1;
            }
            match self
                .bytes
                .get(run_start..self.pos)
                .map(core::str::from_utf8)
            {
                Some(Ok(run)) => out.push_str(run),
                _ => return self.fail(DecodeCode::InvalidUtf8),
            }
            match self.peek() {
                Some(b'"') => {
                    if let Some(offset) = lone {
                        return Err(DecodeError {
                            code: DecodeCode::LoneSurrogate,
                            offset,
                        });
                    }
                    self.pos += 1;
                    return Ok(out.into_boxed_str());
                }
                Some(b'\\') => {
                    let at = self.pos;
                    match self.escape()? {
                        Some(c) => out.push(c),
                        None => lone = lone.or(Some(at)),
                    }
                }
                _ => return self.fail(DecodeCode::MalformedJson),
            }
        }
        self.fail(DecodeCode::MalformedJson)
    }

    /// `None` is half of a surrogate pair, which the caller notes.
    fn escape(&mut self) -> Result<Option<char>, DecodeError> {
        self.pos += 1;
        let Some(byte) = self.peek() else {
            return self.fail(DecodeCode::MalformedJson);
        };
        self.pos += 1;
        Ok(Some(match byte {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(),
            _ => {
                self.pos -= 2;
                return self.fail(DecodeCode::MalformedJson);
            }
        }))
    }

    fn take_hex4(&mut self) -> Result<u32, DecodeError> {
        let Some(unit) = self.bytes.get(self.pos..).and_then(hex4) else {
            return self.fail(DecodeCode::MalformedJson);
        };
        self.pos += 4;
        Ok(unit)
    }

    /// Python's `py_scanstring`: a high surrogate pairs only with an immediately following
    /// `\\u` low surrogate. Otherwise it stands alone (`None`) and whatever follows is read as
    /// its own escape. Invalid hex in that following `\\u` is malformed, as in Python.
    fn unicode_escape(&mut self) -> Result<Option<char>, DecodeError> {
        let high = self.take_hex4()?;
        if (0xDC00..=0xDFFF).contains(&high) {
            return Ok(None);
        }
        if !(0xD800..=0xDBFF).contains(&high) {
            return Ok(char::from_u32(high));
        }
        if !self.rest_starts_with(b"\\u") {
            return Ok(None);
        }
        let Some(low) = self.bytes.get(self.pos + 2..).and_then(hex4) else {
            return self.fail(DecodeCode::MalformedJson);
        };
        if !(0xDC00..=0xDFFF).contains(&low) {
            return Ok(None);
        }
        self.pos += 6;
        Ok(char::from_u32(
            0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00),
        ))
    }
}
