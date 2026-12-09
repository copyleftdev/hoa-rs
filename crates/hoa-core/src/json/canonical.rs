//! RFC 8785 JSON Canonicalization Scheme (JCS) over a decoded [`Value`] (HOA-051).
//!
//! No whitespace; object members sorted by their names as UTF-16 code units (§3.2.3), arrays in
//! order; strings escaped as ECMAScript's `JSON.stringify` does (§3.2.2.2, the same escaping
//! as [`super::encode`]); numbers as the ECMAScript serialization of the nearest double
//! (§3.2.2.3). Lone surrogates, NaN and infinities cannot occur: the decoder refuses them.
//! Equals `tools/ref/a2a_sign.py` `jcs`; the RFC's own samples are tests below.

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::Value;
use super::encode::string;

enum Frame<'a> {
    Value(&'a Value),
    Key(&'a str),
    Raw(&'static [u8]),
}

/// The JCS form of `value`, as UTF-8 bytes.
#[must_use]
pub fn canonical(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    let mut stack = alloc::vec![Frame::Value(value)];
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Raw(bytes) => out.extend_from_slice(bytes),
            Frame::Key(key) => {
                string(&mut out, key);
                out.push(b':');
            }
            Frame::Value(v) => value_frames(v, &mut out, &mut stack),
        }
    }
    out
}

fn value_frames<'a>(value: &'a Value, out: &mut Vec<u8>, stack: &mut Vec<Frame<'a>>) {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(n) => write_number(n.value(), out),
        Value::String(s) => string(out, s),
        Value::Array(items) => {
            out.push(b'[');
            stack.push(Frame::Raw(b"]"));
            for (i, item) in items.iter().enumerate().rev() {
                stack.push(Frame::Value(item));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
        Value::Object(object) => {
            out.push(b'{');
            stack.push(Frame::Raw(b"}"));
            let mut members: Vec<(&str, &Value)> = object.iter().collect();
            members.sort_by(|a, b| key_order(a.0, b.0));
            for (i, (key, member)) in members.into_iter().enumerate().rev() {
                stack.push(Frame::Value(member));
                stack.push(Frame::Key(key));
                if i > 0 {
                    stack.push(Frame::Raw(b","));
                }
            }
        }
    }
}

/// Member order under JCS: the names compared as UTF-16 code units (§3.2.3).
#[must_use]
pub fn key_order(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Writes `text` as a JCS string (§3.2.2.2).
pub fn write_string(text: &str, out: &mut Vec<u8>) {
    string(out, text);
}

/// Writes a finite double as ECMAScript's `Number::toString` does (§3.2.2.3). Zero of either
/// sign is `0`. Non-finite values cannot come from the decoder; they are written as `null`.
pub fn write_number(value: f64, out: &mut Vec<u8>) {
    if !value.is_finite() {
        out.extend_from_slice(b"null");
        return;
    }
    if value == 0.0 {
        out.push(b'0');
        return;
    }
    if value < 0.0 {
        out.push(b'-');
    }
    // `{:e}` gives the fewest digits that round-trip; formatting again at that precision rounds
    // the exact value, so a tie goes to the even digit as ECMA-262's Note 2 asks.
    let shortest = alloc::format!("{:e}", value.abs());
    let precision = shortest
        .split_once('e')
        .map_or(0, |(m, _)| m.chars().filter(char::is_ascii_digit).count())
        .saturating_sub(1);
    let text = alloc::format!("{:.*e}", precision, value.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let point = exponent.parse::<i32>().unwrap_or(0).saturating_add(1);
    place(&digits, point, out);
}

/// ECMA-262 Number::toString steps 6-10 with digits `d` (k of them) and point position `n`.
fn place(d: &str, n: i32, out: &mut Vec<u8>) {
    let k = i32::try_from(d.len()).unwrap_or(i32::MAX);
    let zeros = |count: i32, out: &mut Vec<u8>| {
        for _ in 0..count.max(0) {
            out.push(b'0');
        }
    };
    let split = usize::try_from(n).unwrap_or(0);
    if k <= n && n <= 21 {
        out.extend_from_slice(d.as_bytes());
        zeros(n - k, out);
    } else if 0 < n && n <= 21 {
        out.extend_from_slice(d.get(..split).unwrap_or(d).as_bytes());
        out.push(b'.');
        out.extend_from_slice(d.get(split..).unwrap_or("").as_bytes());
    } else if -6 < n && n <= 0 {
        out.extend_from_slice(b"0.");
        zeros(-n, out);
        out.extend_from_slice(d.as_bytes());
    } else {
        out.extend_from_slice(d.get(..1).unwrap_or(d).as_bytes());
        if k > 1 {
            out.push(b'.');
            out.extend_from_slice(d.get(1..).unwrap_or("").as_bytes());
        }
        out.push(b'e');
        out.push(if n > 0 { b'+' } else { b'-' });
        out.extend_from_slice(alloc::format!("{}", (n - 1).unsigned_abs()).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::{canonical, write_number};
    use crate::ResourceLimits;
    use crate::json::decode;

    /// RFC 8785 Appendix B (pin `rfc8785`): IEEE 754 bits and their JSON form.
    const SAMPLES: [(u64, &str); 24] = [
        (0x0000_0000_0000_0000, "0"),
        (0x8000_0000_0000_0000, "0"),
        (0x0000_0000_0000_0001, "5e-324"),
        (0x8000_0000_0000_0001, "-5e-324"),
        (0x7fef_ffff_ffff_ffff, "1.7976931348623157e+308"),
        (0xffef_ffff_ffff_ffff, "-1.7976931348623157e+308"),
        (0x4340_0000_0000_0000, "9007199254740992"),
        (0xc340_0000_0000_0000, "-9007199254740992"),
        (0x4430_0000_0000_0000, "295147905179352830000"),
        (0x44b5_2d02_c7e1_4af5, "9.999999999999997e+22"),
        (0x44b5_2d02_c7e1_4af6, "1e+23"),
        (0x44b5_2d02_c7e1_4af7, "1.0000000000000001e+23"),
        (0x444b_1ae4_d6e2_ef4e, "999999999999999700000"),
        (0x444b_1ae4_d6e2_ef4f, "999999999999999900000"),
        (0x444b_1ae4_d6e2_ef50, "1e+21"),
        (0x3eb0_c6f7_a0b5_ed8c, "9.999999999999997e-7"),
        (0x3eb0_c6f7_a0b5_ed8d, "0.000001"),
        (0x41b3_de43_5555_5553, "333333333.3333332"),
        (0x41b3_de43_5555_5554, "333333333.33333325"),
        (0x41b3_de43_5555_5555, "333333333.3333333"),
        (0x41b3_de43_5555_5556, "333333333.3333334"),
        (0x41b3_de43_5555_5557, "333333333.33333343"),
        (0xbecb_f647_612f_3696, "-0.0000033333333333333333"),
        (0x4314_3ff3_c1cb_0959, "1424953923781206.2"),
    ];

    #[test]
    fn numbers_equal_the_rfc_8785_samples() {
        for (bits, want) in SAMPLES {
            let mut out = Vec::new();
            write_number(f64::from_bits(bits), &mut out);
            assert_eq!(
                String::from_utf8(out).unwrap(),
                want,
                "jcs_number: {bits:016x}"
            );
        }
    }

    /// `~` stands for a backslash, so the RFC's escapes reach the decoder as written.
    fn unescape(text: &str) -> String {
        text.replace('~', "\\")
    }

    #[test]
    fn the_rfc_8785_primitives_example_canonicalizes_byte_for_byte() {
        let raw = unescape(concat!(
            r#"{"numbers":[333333333.33333329,1E30,4.50,2e-3,0.000000000000000000000000001],"#,
            r#""string":"~u20ac$~u000F~u000aA'~u0042~u0022~u005c~~~"~/","#,
            r#""literals":[null,true,false]}"#
        ));
        let got = canonical(&decode(raw.as_bytes(), ResourceLimits::JEV_REQUEST).unwrap());
        let got: String = got.iter().map(|b| format!("{b:02x}")).collect();
        // RFC 8785 §3.2.4 gives these bytes in hex.
        let want = concat!(
            "7b226c69746572616c73223a5b6e756c6c2c747275652c66616c73655d2c226e756d62657273223a",
            "5b3333333333333333332e333333333333332c31652b33302c342e352c302e3030322c31652d3237",
            "5d2c22737472696e67223a22e282ac245c75303030665c6e4127425c225c5c5c5c5c222f227d",
        );
        assert_eq!(got, want, "jcs_example");
    }

    #[test]
    fn members_sort_by_utf16_code_units() {
        let raw = unescape(concat!(
            r#"{"~u20ac":"Euro Sign","~r":"Carriage Return","~ufb33":"Hebrew Letter Dalet With Dagesh","#,
            r#""1":"One","~ud83d~ude00":"Emoji: Grinning Face","~u0080":"Control","#,
            r#""~u00f6":"Latin Small Letter O With Diaeresis"}"#
        ));
        let got = canonical(&decode(raw.as_bytes(), ResourceLimits::JEV_REQUEST).unwrap());
        let got = String::from_utf8(got).unwrap();
        let order: Vec<&str> = got.split('"').skip(3).step_by(4).collect();
        assert_eq!(
            order,
            [
                "Carriage Return",
                "One",
                "Control",
                "Latin Small Letter O With Diaeresis",
                "Euro Sign",
                "Emoji: Grinning Face",
                "Hebrew Letter Dalet With Dagesh"
            ],
            "jcs_sort"
        );
    }
}
