//! HOA-008: validating a borrowed probability, confidence or certainty evidence allocates zero
//! bytes. Runs without libtest (`harness = false`) so no harness thread allocates while a
//! region is measured. A planted allocation fails with `allocation_in_validation`.

use std::alloc::System;
use std::io::{self, Write as _};
use std::process::ExitCode;

use hoa_core::{Confidence, Evidence, ExecutionCertainty, Probability, ResponseEvidence};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// Valid, boundary and invalid inputs: refusals must not allocate either.
const INPUTS: [f64; 9] = [
    0.0,
    1.0,
    0.5,
    -0.0,
    1.000_000_1,
    -1e-9,
    f64::NAN,
    f64::INFINITY,
    5e-324,
];

fn probabilities() -> usize {
    INPUTS
        .iter()
        .filter(|v| Probability::try_new(core::hint::black_box(**v)).is_ok())
        .count()
}

fn confidences() -> usize {
    INPUTS
        .iter()
        .filter(|v| Confidence::try_new(core::hint::black_box(**v)).is_ok())
        .count()
}

fn certainties() -> usize {
    let mut count = 0;
    for wrote in [false, true] {
        for response in [
            ResponseEvidence::None,
            ResponseEvidence::DecodedError,
            ResponseEvidence::DecodedOk,
            ResponseEvidence::DecodedAccepted,
        ] {
            let evidence = core::hint::black_box(Evidence { wrote, response });
            if ExecutionCertainty::from_evidence(evidence).resend_without_policy() {
                count += 1;
            }
        }
    }
    count
}

/// A named validation entry point.
type Case = (&'static str, fn() -> usize);

/// Allocations and reallocations made by one call of `f`, after a warm-up call.
fn measured(f: fn() -> usize) -> usize {
    let _warm = core::hint::black_box(f());
    let region = Region::new(GLOBAL);
    let _result = core::hint::black_box(f());
    let change = region.change();
    change.allocations + change.reallocations
}

fn main() -> ExitCode {
    let cases: [Case; 3] = [
        ("Probability::try_new", probabilities),
        ("Confidence::try_new", confidences),
        ("ExecutionCertainty::from_evidence", certainties),
    ];
    let mut failed = 0;
    let mut err = io::stderr().lock();
    for (name, f) in cases {
        let count = measured(f);
        if count != 0 {
            failed += 1;
            let _ok = writeln!(
                err,
                "allocation_in_validation: {name} made {count} allocations"
            );
        }
    }
    let passed = cases.len() - failed;
    let _ok = writeln!(
        io::stdout(),
        "test result: {}. {passed} passed; {failed} failed",
        if failed == 0 { "ok" } else { "FAILED" }
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
