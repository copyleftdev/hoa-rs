//! Replays `verification/fixtures/replay/jev.txt` (HOA-047): each input line through `examples/jev_oracle.rs`,
//! against the expected line `tools/replay_fixtures.py` wrote from the reference. This lets
//! `cargo-mutants`, which runs only `cargo test`, see the differential `make check` runs.

#[allow(
    dead_code,
    reason = "main is for the differential; only the line function is used"
)]
#[path = "../examples/jev_oracle.rs"]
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
    fn every_jev_case_gets_the_reference_verdict() {
        let mut ran = 0;
        for (line, want) in pairs("jev.txt") {
            // Without `experimental-box` a request cannot opt in; those lines need the feature.
            if !cfg!(feature = "experimental-box") && line.split(' ').nth(1) == Some("1") {
                continue;
            }
            let got = super::oracle::case(&line);
            assert_eq!(
                got,
                want,
                "replay_disagrees: {}",
                line.get(..120).unwrap_or(&line)
            );
            ran += 1;
        }
        assert!(ran > 0);
    }
}
