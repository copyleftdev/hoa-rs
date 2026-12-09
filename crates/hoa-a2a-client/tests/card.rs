//! `hoa_a2a_client::card::verify` on every signed-card fixture (HOA-051): each signature gets
//! its intended outcome, and `verified` only where it covers the canonical payload.

#[cfg(test)]
mod card {
    use std::path::Path;

    use hoa_a2a_client::card::{KeySet, verify};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::ResourceLimits;
    use hoa_core::json::{self, Value};

    fn text(object: &Value, key: &str) -> String {
        match object {
            Value::Object(o) => match o.get(key) {
                Some(Value::String(s)) => s.to_string(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    fn get<'a>(object: &'a Value, key: &str) -> &'a Value {
        match object {
            Value::Object(o) => o.get(key).unwrap(),
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn every_fixture_gets_its_intended_outcome() {
        // Relative to the package, where cargo runs tests: a path baked in with env! would
        // survive in an artifact cargo reuses from another checkout (tools/merge-pr's archive).
        let dir = Path::new("../../verification/fixtures/a2a/cards");
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        assert!(paths.len() >= 19, "fixtures_missing: {}", paths.len());
        for path in paths {
            let raw = std::fs::read(&path).unwrap();
            let case = json::decode(&raw, ResourceLimits::JEV_REQUEST).unwrap();
            let name = text(&case, "name");
            let card = text(&case, "card");
            let parsed =
                A2aObject::decode("AgentCard", card.as_bytes(), ResourceLimits::JEV_REQUEST);
            let expect = get(&case, "expect");
            let Ok(card) = parsed else {
                let code = parsed.unwrap_err().code.name();
                assert_eq!(
                    code,
                    text(expect, "refused"),
                    "card_verdict_mismatch: {name}"
                );
                continue;
            };
            let Value::Array(keys) = get(&case, "keys").clone() else {
                panic!("{name}: keys");
            };
            let got: Vec<&str> = verify(&card, &KeySet::new(keys))
                .iter()
                .map(|o| o.name())
                .collect();
            let Value::Array(want) = expect else {
                panic!("{name}: expect");
            };
            let want: Vec<String> = want
                .iter()
                .map(|v| match v {
                    Value::String(s) => s.to_string(),
                    _ => String::new(),
                })
                .collect();
            for (g, w) in got.iter().zip(&want) {
                assert!(
                    *g != "verified" || w != "signature_mismatch",
                    "noncanonical_payload_verified: {name}"
                );
            }
            assert_eq!(got, want, "card_verdict_mismatch: {name}");
        }
    }
}
