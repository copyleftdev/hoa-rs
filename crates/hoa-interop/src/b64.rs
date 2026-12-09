//! Standard base64 with padding (RFC 4648 §4), the JSON form of protobuf `bytes` (§5.7 of the
//! A2A spec, ProtoJSON); decoding also takes it unpadded, as ProtoJSON parsers do.

use alloc::string::String;
use alloc::vec::Vec;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn sextet(c: u8) -> Option<u32> {
    let i = ALPHABET.iter().position(|a| *a == c)?;
    u32::try_from(i).ok()
}

/// The bytes `text` encodes, or `None`.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 || body.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3 + 2);
    for chunk in body.as_bytes().chunks(4) {
        let mut acc = 0_u32;
        for c in chunk {
            acc = (acc << 6) | sextet(*c)?;
        }
        let (keep, spare) = match chunk.len() {
            4 => (3, 0),
            3 => (2, 2),
            _ => (1, 4),
        };
        let shifted = (acc >> spare).to_be_bytes();
        out.extend_from_slice(shifted.get(4 - keep..)?);
    }
    Some(out)
}

/// `raw` as padded base64.
pub(crate) fn encode(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len().div_ceil(3) * 4);
    for chunk in raw.chunks(3) {
        let mut acc = 0_u32;
        for b in chunk {
            acc = (acc << 8) | u32::from(*b);
        }
        let bits = chunk.len() * 8;
        let chars = bits.div_ceil(6);
        acc <<= chars * 6 - bits;
        for i in (0..chars).rev() {
            let index = usize::try_from((acc >> (i * 6)) & 63).unwrap_or(0);
            out.push(char::from(ALPHABET.get(index).copied().unwrap_or(b'A')));
        }
        for _ in chars..4 {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn round_trips_both_paddings_and_refuses_other_characters() {
        for raw in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            &[0xfb, 0xff],
        ] {
            let text = encode(raw);
            assert_eq!(decode(&text).unwrap(), raw);
            assert_eq!(decode(text.trim_end_matches('=')).unwrap(), raw);
        }
        assert_eq!(encode(b"foob"), "Zm9vYg==");
        assert_eq!(encode(&[0xfb, 0xff]), "+/8=");
        for bad in ["Zm9vY", "a-b", "Zg===", "Z"] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }
}
