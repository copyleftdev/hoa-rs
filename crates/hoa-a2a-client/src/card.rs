//! Agent Card signature verification (A2A §8.4.3, RFC 7515, RFC 7518, RFC 8037; HOA-051).
//!
//! [`verify`] checks every signature of a validated `AgentCard` against keys the caller
//! supplies, and reports one [`Outcome`] per signature, the first that applies, in this order:
//! the protected header, `crit`, `alg`, `kid`, the algorithm, the key, the signature. The
//! signing input is `protected || "." || BASE64URL(payload)`, where the payload is
//! [`hoa_a2a_types::signing::payload`]: defaults removed, `signatures` excluded, RFC 8785 form.
//!
//! [`Outcome::Verified`] means the signature checks out under a key the caller gave. It never
//! means trusted: whether that key belongs to the agent, and is neither expired nor revoked, is
//! the caller's to decide (§8.4.3). HOA fetches no key; `jku` is not followed. Equals
//! `tools/ref/a2a_sign.py` `verify`, whose signature checks run on OpenSSL.

use alloc::vec::Vec;

use aws_lc_rs::signature::{
    self, ECDSA_P256_SHA256_FIXED, ECDSA_P384_SHA384_FIXED, ED25519, RsaPublicKeyComponents,
    UnparsedPublicKey,
};
use hoa_a2a_types::signing;
use hoa_a2a_types::wire::A2aObject;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Object, Value};

mod base64url;

use base64url::{decode, encode};

/// What one signature's check found. Names equal the reference's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The signature covers the canonical payload under a key the caller supplied. This is
    /// not trust.
    Verified,
    /// `protected` is not unpadded base64url of a JSON object.
    HeaderMalformed,
    /// The header has `crit`; HOA understands no extension (RFC 7515 §4.1.11).
    CritUnsupported,
    /// No string `alg`.
    AlgMissing,
    /// No string `kid` (§8.4.2 requires one).
    KidMissing,
    /// `alg` is not ES256, ES384, RS256 or EdDSA.
    AlgUnsupported,
    /// No supplied key has that `kid`.
    KeyUnknown,
    /// The key's type, curve or `alg` does not fit the header's `alg`.
    KeyMismatch,
    /// The key's members are missing or of the wrong length.
    KeyMalformed,
    /// An RSA key under 2048 bits (RFC 7518 §3.3).
    KeyTooSmall,
    /// An RSA key over 8192 bits.
    KeyTooLarge,
    /// `signature` is not unpadded base64url.
    SignatureMalformed,
    /// The signature does not verify.
    SignatureMismatch,
}

impl Outcome {
    /// The reference's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::HeaderMalformed => "header_malformed",
            Self::CritUnsupported => "crit_unsupported",
            Self::AlgMissing => "alg_missing",
            Self::KidMissing => "kid_missing",
            Self::AlgUnsupported => "alg_unsupported",
            Self::KeyUnknown => "key_unknown",
            Self::KeyMismatch => "key_mismatch",
            Self::KeyMalformed => "key_malformed",
            Self::KeyTooSmall => "key_too_small",
            Self::KeyTooLarge => "key_too_large",
            Self::SignatureMalformed => "signature_malformed",
            Self::SignatureMismatch => "signature_mismatch",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alg {
    Es256,
    Es384,
    Rs256,
    EdDsa,
}

impl Alg {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "ES256" => Some(Self::Es256),
            "ES384" => Some(Self::Es384),
            "RS256" => Some(Self::Rs256),
            "EdDSA" => Some(Self::EdDsa),
            _ => None,
        }
    }

    /// `kty`, `crv`, and the coordinate length.
    const fn key_type(self) -> (&'static str, Option<&'static str>, usize) {
        match self {
            Self::Es256 => ("EC", Some("P-256"), 32),
            Self::Es384 => ("EC", Some("P-384"), 48),
            Self::Rs256 => ("RSA", None, 0),
            Self::EdDsa => ("OKP", Some("Ed25519"), 32),
        }
    }
}

fn text<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    match object.get(key) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// The JWKs the caller trusts enough to check signatures with.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct KeySet {
    keys: Vec<Object>,
}

impl KeySet {
    /// Keys from JWK objects; anything that is not an object is skipped.
    #[must_use]
    pub fn new(keys: Vec<Value>) -> Self {
        let keys = keys
            .into_iter()
            .filter_map(|k| match k {
                Value::Object(o) => Some(o),
                _ => None,
            })
            .collect();
        Self { keys }
    }

    fn find(&self, kid: &str) -> Option<&Object> {
        self.keys.iter().find(|k| text(k, "kid") == Some(kid))
    }
}

/// One outcome per signature of `card`, in order; empty for an unsigned card or one that is
/// not an `AgentCard`.
#[must_use]
pub fn verify(card: &A2aObject, keys: &KeySet) -> Vec<Outcome> {
    let (Some(payload), Value::Object(document)) = (signing::payload(card), card.document()) else {
        return Vec::new();
    };
    let Some(Value::Array(signatures)) = document.get("signatures") else {
        return Vec::new();
    };
    let encoded = encode(&payload);
    signatures
        .iter()
        .map(|sig| match sig {
            Value::Object(sig) => one(sig, keys, &encoded),
            _ => Outcome::HeaderMalformed,
        })
        .collect()
}

fn header(protected: Option<&str>) -> Option<Object> {
    let raw = decode(protected?)?;
    match json::decode(&raw, ResourceLimits::JEV_REQUEST) {
        Ok(Value::Object(header)) => Some(header),
        _ => None,
    }
}

fn one(sig: &Object, keys: &KeySet, encoded_payload: &str) -> Outcome {
    let protected = text(sig, "protected");
    let Some(head) = header(protected) else {
        return Outcome::HeaderMalformed;
    };
    if head.get("crit").is_some_and(|v| !matches!(v, Value::Null)) {
        return Outcome::CritUnsupported;
    }
    let Some(alg_name) = text(&head, "alg") else {
        return Outcome::AlgMissing;
    };
    let Some(kid) = text(&head, "kid") else {
        return Outcome::KidMissing;
    };
    let Some(alg) = Alg::parse(alg_name) else {
        return Outcome::AlgUnsupported;
    };
    let Some(jwk) = keys.find(kid) else {
        return Outcome::KeyUnknown;
    };
    if let Err(outcome) = check_key(alg, alg_name, jwk) {
        return outcome;
    }
    let Some(signature) = text(sig, "signature").and_then(decode) else {
        return Outcome::SignatureMalformed;
    };
    let mut input = Vec::from(protected.unwrap_or("").as_bytes());
    input.push(b'.');
    input.extend_from_slice(encoded_payload.as_bytes());
    if crypto_verify(alg, jwk, &input, &signature) {
        Outcome::Verified
    } else {
        Outcome::SignatureMismatch
    }
}

fn check_key(alg: Alg, alg_name: &str, jwk: &Object) -> Result<(), Outcome> {
    let (kty, crv, size) = alg.key_type();
    if text(jwk, "kty") != Some(kty) || crv.is_some() && text(jwk, "crv") != crv {
        return Err(Outcome::KeyMismatch);
    }
    if jwk.get("alg").is_some_and(|a| !matches!(a, Value::Null))
        && text(jwk, "alg") != Some(alg_name)
    {
        return Err(Outcome::KeyMismatch);
    }
    if alg == Alg::Rs256 {
        let (Some(n), Some(e)) = (member(jwk, "n"), member(jwk, "e")) else {
            return Err(Outcome::KeyMalformed);
        };
        if n.is_empty() || e.is_empty() {
            return Err(Outcome::KeyMalformed);
        }
        return match bit_length(&n) {
            ..2048 => Err(Outcome::KeyTooSmall),
            8193.. => Err(Outcome::KeyTooLarge),
            _ => Ok(()),
        };
    }
    let coords: &[&str] = if kty == "EC" { &["x", "y"] } else { &["x"] };
    if coords
        .iter()
        .all(|c| member(jwk, c).is_some_and(|v| v.len() == size))
    {
        Ok(())
    } else {
        Err(Outcome::KeyMalformed)
    }
}

fn member(jwk: &Object, key: &str) -> Option<Vec<u8>> {
    text(jwk, key).and_then(decode)
}

fn bit_length(big_endian: &[u8]) -> usize {
    let Some(first) = big_endian.iter().position(|b| *b != 0) else {
        return 0;
    };
    let rest = big_endian.len().saturating_sub(first);
    let top = big_endian.get(first).map_or(0, |b| 8 - b.leading_zeros());
    rest.saturating_sub(1)
        .saturating_mul(8)
        .saturating_add(usize::try_from(top).unwrap_or(0))
}

fn crypto_verify(alg: Alg, jwk: &Object, input: &[u8], sig: &[u8]) -> bool {
    let get = |k| member(jwk, k).unwrap_or_default();
    match alg {
        Alg::Rs256 => {
            let key = RsaPublicKeyComponents {
                n: get("n"),
                e: get("e"),
            };
            key.verify(&signature::RSA_PKCS1_2048_8192_SHA256, input, sig)
                .is_ok()
        }
        Alg::EdDsa => UnparsedPublicKey::new(&ED25519, get("x"))
            .verify(input, sig)
            .is_ok(),
        Alg::Es256 | Alg::Es384 => {
            let mut point = alloc::vec![0x04];
            point.extend_from_slice(&get("x"));
            point.extend_from_slice(&get("y"));
            let algorithm = if alg == Alg::Es256 {
                &ECDSA_P256_SHA256_FIXED
            } else {
                &ECDSA_P384_SHA384_FIXED
            };
            UnparsedPublicKey::new(algorithm, point)
                .verify(input, sig)
                .is_ok()
        }
    }
}
