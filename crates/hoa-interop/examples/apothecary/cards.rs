//! Signed Agent Cards. Each regional pharmacy signs its card with its own Ed25519 key; the
//! router holds the three public keys and verifies every card before it routes anything.
//!
//! The keys come from fixed seeds so the run repeats exactly. Never derive a real key that way.

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use hoa_a2a_client::card::{KeySet, verify};
use hoa_a2a_types::signing;
use hoa_a2a_types::wire::A2aObject;
use hoa_core::ResourceLimits;
use hoa_core::json::{self, Value};

use crate::formulary::{REGIONS, Region, quoted};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Unpadded base64url, as JWS uses.
pub(crate) fn b64u(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            let index = usize::try_from((n >> (18 - 6 * i)) & 63).unwrap_or(0);
            out.push(char::from(ALPHABET.get(index).copied().unwrap_or(b'A')));
        }
    }
    out
}

fn key(seed: u8) -> Result<Ed25519KeyPair, String> {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).map_err(|e| format!("demo key: {e}"))
}

fn unsigned(region: &Region) -> String {
    format!(
        "{{\"version\":\"1.0.0\",\"name\":{},\"description\":{},\"supported_interfaces\":[{{\"url\":{},\
         \"protocolBinding\":\"JSONRPC\",\"protocolVersion\":\"1.0\",\"tenant\":\"\"}}],\
         \"capabilities\":{{\"streaming\":true}},\"defaultInputModes\":[\"application/json\"],\
         \"defaultOutputModes\":[\"application/json\"],\"skills\":[{{\"id\":\"fill\",\"name\":\
         \"Fill a prescription\",\"description\":\"Dispenses an order routed to this region\",\
         \"tags\":[\"pharmacy\"],\"examples\":[]}}]}}",
        quoted(&format!("{} Pharmacy", region.name)),
        quoted(&format!("Apothecary regional pharmacy, {}", region.area)),
        quoted(&format!("https://{}.apothecary.example/a2a", region.key)),
    )
}

/// `card` signed by `pair` under key id `kid`.
fn sign(card: &str, kid: &str, pair: &Ed25519KeyPair) -> Result<A2aObject, String> {
    let limits = ResourceLimits::JEV_REQUEST;
    let parsed = A2aObject::decode("AgentCard", card.as_bytes(), limits)
        .map_err(|e| format!("card: {e:?}"))?;
    let payload = signing::payload(&parsed).ok_or("not an AgentCard")?;
    let protected = b64u(
        format!(
            "{{\"alg\":\"EdDSA\",\"typ\":\"JOSE\",\"kid\":{}}}",
            quoted(kid)
        )
        .as_bytes(),
    );
    let signature = pair.sign(format!("{protected}.{}", b64u(&payload)).as_bytes());
    let body = card.strip_suffix('}').ok_or("card is not an object")?;
    let signed = format!(
        "{body},\"signatures\":[{{\"protected\":\"{protected}\",\"signature\":\"{}\"}}]}}",
        b64u(signature.as_ref())
    );
    A2aObject::decode("AgentCard", signed.as_bytes(), limits)
        .map_err(|e| format!("signed card: {e:?}"))
}

fn jwk(kid: &str, pair: &Ed25519KeyPair) -> Result<Value, String> {
    let text = format!(
        "{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"kid\":{},\"x\":\"{}\"}}",
        quoted(kid),
        b64u(pair.public_key().as_ref())
    );
    json::decode(text.as_bytes(), ResourceLimits::JEV_REQUEST).map_err(|e| format!("jwk: {e:?}"))
}

/// One card the router was offered, and what verification said.
#[derive(Debug)]
pub(crate) struct Checked {
    pub(crate) name: String,
    pub(crate) region: &'static str,
    pub(crate) kid: String,
    pub(crate) outcome: &'static str,
    pub(crate) trusted: bool,
}

/// The three genuine cards and one impostor that claims to be Southreach, checked against the
/// router's trusted keys.
pub(crate) fn check_all() -> Result<Vec<Checked>, String> {
    let mut keys = Vec::new();
    let mut offered = Vec::new();
    for (n, region) in REGIONS.iter().enumerate() {
        let seed = u8::try_from(n + 1).unwrap_or(1);
        let pair = key(seed)?;
        let kid = format!("{}-1", region.key);
        keys.push(jwk(&kid, &pair)?);
        offered.push((region, kid.clone(), sign(&unsigned(region), &kid, &pair)?));
    }
    if let Some(southreach) = REGIONS.iter().find(|r| r.key == "southreach") {
        let impostor = key(0xEE)?;
        let kid = "southreach-1".to_owned();
        offered.push((
            southreach,
            kid.clone(),
            sign(&unsigned(southreach), &kid, &impostor)?,
        ));
    }
    let trusted = KeySet::new(keys);
    Ok(offered
        .iter()
        .map(|(region, kid, card)| {
            let outcomes = verify(card, &trusted);
            let outcome = outcomes.first().map_or("unsigned", |o| o.name());
            Checked {
                name: format!("{} Pharmacy", region.name),
                region: region.key,
                kid: kid.clone(),
                outcome,
                trusted: outcome == "verified" && outcomes.len() == 1,
            }
        })
        .collect())
}
