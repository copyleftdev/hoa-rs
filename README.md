# hoa

Composable Rust primitives for Jev's System One API and the [A2A](https://a2a-protocol.org) protocol: types, validators, codecs, transport and limits. No framework and no orchestration. Policy stays with you.

HOA gives Rust programs typed access to Jev's judgments (Choice, Score, Noul, and experimental Box) and to A2A 1.0 (agent cards, messages, tasks, streams). Each family is usable on its own, and an optional adapter carries a Jev inference through A2A.

```toml
[dependencies]
hoa = { version = "0.1", features = ["jev"] }
```

```rust
use hoa::jev::types::{RequestOptions, validate_request};

let request = validate_request(
    br#"{"model":"jev-latest","state":"s","questions":{"q":{"type":"noul","instructions":"?"}}}"#,
    RequestOptions::default(),
);
assert!(request.is_ok());
```

## What it guarantees

- **Refuse what the contract forbids.** Requests and responses are validated against the pinned Jev contract and the A2A 1.0 specification, before sending and after receiving. A refusal names its rule.
- **Represent, never interpret.** Probabilities, model identity and usage leave HOA exactly as they arrived: no clamping, no normalization, no thresholds. HOA never ranks or routes on an answer.
- **Say how sure it is that a request ran.** Every call reports its execution certainty: not transmitted, unknown, rejected, accepted or completed, derived only from what the attempt observed. The retry classifier never resends a call that may already have run, unless the call is idempotent or you opted it in, so a retry does not bill an inference twice behind your back.
- **Bound everything external.** Body sizes, nesting depth, stream events, connections and deadlines all take a bound, and you choose it: HOA has no hidden default limits or timeouts. A permit is taken before memory is allocated. There is no unbounded queue, and nothing is dropped silently.

## Crates

| Crate | What it is |
|---|---|
| [`hoa`](https://docs.rs/hoa) | Optional facade, selected by feature. No default features. |
| [`hoa-core`](https://docs.rs/hoa-core) | Bounded primitives: probabilities, confidences, identifiers, resource limits, execution certainty, error kinds. |
| [`hoa-codec`](https://docs.rs/hoa-codec) | Bounded, incremental strict JSON and SSE decoding and encoding. |
| [`hoa-transport`](https://docs.rs/hoa-transport) | Connection pool, executor, deadlines, permits, the retry classifier and an HTTP/1.1 adapter. |
| [`hoa-jev-types`](https://docs.rs/hoa-jev-types) | Jev System One questions, answers, requests and responses, validated against the pinned contract. |
| [`hoa-jev-client`](https://docs.rs/hoa-jev-client) | Jev System One execution over the HOA transport. |
| [`hoa-a2a-types`](https://docs.rs/hoa-a2a-types) | A2A 1.0 objects, validation and the task lifecycle validator. |
| [`hoa-a2a-client`](https://docs.rs/hoa-a2a-client) | A2A 1.0 client operations, including Agent Card signature verification. |
| [`hoa-a2a-server`](https://docs.rs/hoa-a2a-server) | Embeddable A2A 1.0 JSON-RPC handlers; you own HTTP and persistence. |
| [`hoa-interop`](https://docs.rs/hoa-interop) | Jev inference envelopes and adapters over A2A. |

Every crate is `#![forbid(unsafe_code)]`, and each one's front page on docs.rs has a worked example.

## Status

0.1.0 is the first release and is pre-1.0. A breaking change takes a minor version bump, and a SemVer check refuses one that lacks it.

- [Compatibility](docs/compatibility.md): the pinned protocol versions, the bindings, the toolchain and the features.
- [Known limitations](docs/known-limitations.md): what HOA does not do yet, such as HTTP/2, gRPC and push notifications.
- [Conformance](docs/conformance.md): a snapshot of the A2A kits' results (a2a-tck and a2a-itk against the official Rust and Python SDKs) and of the live Jev run, all recorded on the sources of this release.

## Development

HOA is developed in a private repository that also holds its specification, research and run records. This repository is generated from it for each release, so a pull request here is ported there by hand. Issues are welcome.

`make check` runs the formatting and lint checks, the tests and the documentation build. It needs Rust 1.99 (pinned in `rust-toolchain.toml`), and `cmake` and a C compiler for AWS-LC.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
