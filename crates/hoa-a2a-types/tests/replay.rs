//! Replays `verification/fixtures/replay/a2a.txt` (HOA-047): each input line through `examples/a2a_oracle.rs`,
//! against the expected line `tools/replay_fixtures.py` wrote from the reference. This lets
//! `cargo-mutants`, which runs only `cargo test`, see the differential `make check` runs.

#[allow(
    dead_code,
    reason = "main is for the differential; only the line function is used"
)]
#[path = "../examples/a2a_oracle.rs"]
mod oracle;

#[cfg(test)]
mod replay {
    /// The (input, expected) pairs of one replay file.
    fn pairs(name: &str) -> Vec<(String, String)> {
        // Relative to the package, where cargo runs tests.
        let path = format!("../../verification/fixtures/replay/{name}");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines.len().is_multiple_of(2) && !lines.is_empty(),
            "{path}: odd or empty"
        );
        lines
            .chunks(2)
            .map(|p| (p[0].to_owned(), p[1].to_owned()))
            .collect()
    }

    #[test]
    fn every_lifecycle_case_gets_the_reference_verdict() {
        for (line, want) in pairs("a2a.txt") {
            let got = super::oracle::answer(&line);
            if line == "clauses" {
                // Rust cites a subset of the reference's clauses, each with its exact diagnostic.
                let cited: Vec<&str> = want.split(" | ").collect();
                let ours: Vec<&str> = got.split(" | ").collect();
                assert_eq!(ours.len(), hoa_a2a_types::lifecycle::Clause::ALL.len());
                for clause in ours {
                    assert!(cited.contains(&clause), "replay_disagrees: clause {clause}");
                }
                continue;
            }
            assert_eq!(got, want, "replay_disagrees: {line}");
        }
    }
}
