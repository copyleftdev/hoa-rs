# hoa

hoa is a set of Rust crates for two protocols: the System One API, which [TypeSafe AI](https://typesafe.ai) serves its [Jev](https://docs.typesafe.ai/introduction) model through, and the [A2A](https://a2a-protocol.org) agent protocol, version 1.0. The crates cover types, validators, codecs, transport and limits. What to do with an answer is left to your code.

hoa is an independent open-source project. TypeSafe didn't write it and doesn't endorse or support it, and it isn't an official A2A SDK either. Jev, System One and TypeSafe are TypeSafe's names, used here only to say what hoa talks to. Calling Jev needs your own TypeSafe API key, from [console.typesafe.ai](https://console.typesafe.ai/). Jev's models and prices are on [docs.typesafe.ai/models](https://docs.typesafe.ai/models).

The two sides work on their own. With the Jev crates, a program sends typed questions and gets typed answers back: Choice, Score, Noul, and the experimental Box. With the A2A crates it reads agent cards and sends or serves messages, tasks and streams. `hoa-interop` carries a Jev inference over A2A when you want both.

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

## What it promises

Requests and responses are checked against the pinned Jev contract and the A2A 1.0 specification, before sending and after receiving. When hoa refuses something, the error names the rule it broke.

Answers come back exactly as they arrived. hoa doesn't clamp or normalize probabilities, model identity or usage, apply thresholds, or rank and route on an answer.

Every call reports how sure hoa is that the request ran: not transmitted, unknown, rejected, accepted or completed, based only on what the attempt observed. The retry classifier won't resend a call that may already have run unless the call is idempotent or you opted it in, so a retry can't bill an inference twice without you knowing.

Everything that comes from outside has a bound, and you set it: body size, nesting depth, stream events, connections and deadlines. There are no hidden default limits or timeouts. A permit is taken before memory is allocated, no queue is unbounded, and nothing is dropped silently.

## Crates

| Crate | What it is |
|---|---|
| [`hoa`](https://docs.rs/hoa) | Optional facade, selected by feature. No default features. |
| [`hoa-core`](https://docs.rs/hoa-core) | Bounded primitives: probabilities, confidences, identifiers, resource limits, execution certainty, error kinds. |
| [`hoa-codec`](https://docs.rs/hoa-codec) | Bounded, incremental strict JSON and SSE decoding and encoding. |
| [`hoa-transport`](https://docs.rs/hoa-transport) | Connection pool, executor, deadlines, permits, the retry classifier and an HTTP/1.1 adapter. |
| [`hoa-jev-types`](https://docs.rs/hoa-jev-types) | Jev System One questions, answers, requests and responses, validated against the pinned contract. |
| [`hoa-jev-client`](https://docs.rs/hoa-jev-client) | Jev System One calls over the hoa transport. |
| [`hoa-a2a-types`](https://docs.rs/hoa-a2a-types) | A2A 1.0 objects, validation and the task lifecycle validator. |
| [`hoa-a2a-client`](https://docs.rs/hoa-a2a-client) | A2A 1.0 client operations, including Agent Card signature verification. |
| [`hoa-a2a-server`](https://docs.rs/hoa-a2a-server) | Embeddable A2A 1.0 JSON-RPC handlers. You own HTTP and persistence. |
| [`hoa-interop`](https://docs.rs/hoa-interop) | Jev inference envelopes and adapters over A2A. |

Every crate is `#![forbid(unsafe_code)]`, and each one's front page on docs.rs has a worked example.

## Example: Countinghouse

[Countinghouse](crates/hoa-interop/examples/countinghouse) is an accounts-payable desk run by agents. A clerk sends the day's invoices to an auditor agent over A2A. The auditor asks Jev three typed questions about each one (is it a duplicate, which ledger category, how risky) and answers with an A2A artifact. A controller turns those answers into decisions with its own rules and sends what it approved to a treasurer agent, which answers with a payment run. The vendors are made up.

```sh
# Replays a recorded Jev response: no key, no network.
cargo run -p hoa-interop --example countinghouse -- --recorded
# Asks Jev itself, with your TypeSafe API key.
cargo run -p hoa-interop --example countinghouse -- --live KEY_FILE /etc/ssl/certs/ca-certificates.crt
```

The agents share one process, so their A2A messages go through the server's JSON-RPC dispatch rather than over HTTP.

## Example: Apothecary

[Apothecary](crates/hoa-interop/examples/apothecary) is a pharmacy network across three regions, and it goes further into A2A than Countinghouse:

- Each regional pharmacy signs its Agent Card. The router checks every card against the keys it trusts, and refuses an impostor that claims to be one of them.
- A triage agent asks Jev four typed questions about each prescription in one request: is it complete, how must it be handled, how urgent is it, and is there an interaction or dosing concern a pharmacist should review.
- The router follows the network's rules. Controlled medicines go only where a region is licensed, and cold-chain orders only where there is capacity. A region that keeps its patient records in the region never has an order sent elsewhere; any other order can be rerouted, without the patient's name.
- An order Jev flags waits in `INPUT_REQUIRED` until a pharmacist answers on the same task. The order is then either rejected, or released and filled.
- Every fill streams its steps, and the router checks the stream against A2A's rules as it reads it.

The patients, regions, rules and clinical notes are made up, and nothing in the example is medical advice. Jev only raises flags; the pharmacist decides. The pharmacist's decisions are written into the example so each run repeats.

```sh
cargo run -p hoa-interop --example apothecary -- --recorded
```

## Example: Tracewright

[Tracewright](crates/hoa-interop/examples/tracewright) is an incident review by agents. It pairs Jev with [vajra](https://github.com/copyleftdev/vajra), a deterministic structural-analysis engine:

- A tracer agent reviews a log corpus from a made-up outage with two MCP tool calls to `vajra-mcp`. `vajra_cascade` finds, on each component, the last event before its first failure. `vajra_drift` shows what changed between the quiet window and the incident.
- An analyst asks Jev about every chain in one request: what part it played (root cause, propagated or unrelated), how likely it is the root cause, what kind of cause it was, and how severe the incident was.
- The desk names the root cause by its own rule. A scribe agent streams the written review back over A2A, one section per artifact chunk, and the desk checks the stream against A2A's rules as it reads it.

The corpus includes a disk alarm that fires before the real cause. Taking the earliest failure as the cause would blame it; the review rules it out.

The logs, services and people are fictional. `--recorded` replays Jev's response and vajra's tool replies from a live run, so it needs no key and no vajra install; `--live` starts `vajra-mcp` and calls Jev.

```sh
cargo run -p hoa-interop --example tracewright -- --recorded
```

## Status

hoa is pre-1.0. Until 1.0, a breaking change takes a minor version bump, and a SemVer check refuses a release that breaks the API without one.

- [Compatibility](docs/compatibility.md) lists the pinned protocol versions, the bindings, the toolchain and the features.
- [Known limitations](docs/known-limitations.md) covers what hoa doesn't do yet, such as HTTP/2, gRPC and push notifications.
- [Conformance](docs/conformance.md) is a snapshot of the A2A test kits' results (a2a-tck, and a2a-itk against the official Rust and Python SDKs) and of the live Jev run, all recorded on the sources of this release.

The project site, with the architecture drawn tier by tier, is at [copyleftdev.github.io/hoa-rs](https://copyleftdev.github.io/hoa-rs/).

## Development

hoa is developed in a private repository that also holds its specification, research and run records. This repository is generated from it at each release, so a pull request here gets ported over by hand. Issues are welcome.

`make check` runs the formatting and lint checks, the tests and the documentation build. It needs Rust 1.99 (pinned in `rust-toolchain.toml`), plus `cmake` and a C compiler for AWS-LC.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
