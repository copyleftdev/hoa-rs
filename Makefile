# The checks for the published crates. HOA's full gate (specifications, differentials against the
# reference models, mutation and fault controls) runs in its development repository.
.PHONY: check
check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
	cargo test --workspace --all-features --locked
	RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked
