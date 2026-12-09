//! Unpadded base64url (RFC 4648 §5, as RFC 7515 §2 uses it), strict: no padding, no other
//! characters, no leftover bits; as `tools/ref/a2a_sign.py` `b64url`.

use alloc::string::String;
use alloc::vec::Vec;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn sextet(c: u8) -> Option<u32> {
    let i = ALPHABET.iter().position(|a| *a == c)?;
    u32::try_from(i).ok()
}

/// The bytes `text` encodes, or `None`.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.as_bytes().chunks(4) {
        let mut acc = 0_u32;
        for c in chunk {
            acc = (acc << 6) | sextet(*c)?;
        }
        let (keep, spare) = match chunk.len() {
            4 => (3, 0),
            3 => (2, 2),
            _ => (1, 4),
        };
        if acc & ((1 << spare) - 1) != 0 {
            return None;
        }
        let shifted = (acc >> spare).to_be_bytes();
        let start = 4 - keep;
        out.extend_from_slice(shifted.get(start..)?);
    }
    Some(out)
}

/// `raw` as unpadded base64url.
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
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn round_trips_and_refuses_what_is_not_strict_base64url() {
        for raw in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0xfb, 0xff],
        ] {
            assert_eq!(decode(&encode(raw)).unwrap(), raw);
        }
        assert_eq!(encode(&[0xfb, 0xff]), "-_8");
        for bad in ["Zg=", "Zg==", "Zh", "a+b", "a/b=", "A", "Zm9vY"] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }
}
