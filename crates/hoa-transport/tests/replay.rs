//! Replays `verification/fixtures/replay/sim.txt` and `errors.txt` (HOA-047): each input line through the simulator
//! and error-map oracles,
//! against the expected line `tools/replay_fixtures.py` wrote from the reference. This lets
//! `cargo-mutants`, which runs only `cargo test`, see the differential `make check` runs.

#[allow(
    dead_code,
    reason = "main is for the differential; only the line function is used"
)]
#[path = "../examples/sim_oracle.rs"]
mod sim;

#[allow(
    dead_code,
    reason = "main is for the differential; only the line function is used"
)]
#[path = "../examples/errors_oracle.rs"]
mod errors;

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
    fn every_simulated_seed_gives_the_reference_trace() {
        for (line, want) in pairs("sim.txt") {
            assert_eq!(super::sim::trace(&line), want, "replay_disagrees: {line}");
        }
    }

    #[test]
    fn every_error_and_resend_case_gets_the_reference_verdict() {
        for (line, want) in pairs("errors.txt") {
            assert_eq!(
                super::errors::answer(&line),
                want,
                "replay_disagrees: {line}"
            );
        }
    }
}
