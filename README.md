# hoa

Software is good at exact questions, like "is this number bigger than that one?" It is bad at fuzzy ones: does this email sound angry, is this invoice a duplicate, which team should take this ticket?

hoa is a small set of Rust libraries for asking those fuzzy questions. Your program sends one to [Jev](https://docs.typesafe.ai/introduction), a model made by [TypeSafe AI](https://typesafe.ai), and gets back a typed answer it can use straight away: a probability, a choice from a list, or a score. Your code still makes the decision, the same way it would with a row from a database.

hoa also speaks [A2A](https://a2a-protocol.org) (Agent2Agent, version 1.0), an open protocol that lets separate programs, or "agents", hand each other tasks and results. You can use the Jev side, the A2A side, or both together.

hoa is an independent open-source project. TypeSafe didn't write it and doesn't endorse or support it, and it isn't an official A2A library either. Jev, System One (the API Jev is served through) and TypeSafe are TypeSafe's names, used here only to say what hoa talks to. To call Jev you need your own TypeSafe API key, from [console.typesafe.ai](https://console.typesafe.ai/). Jev's models and prices are listed at [docs.typesafe.ai/models](https://docs.typesafe.ai/models).

## Getting started

Add hoa with the feature you need:

```toml
[dependencies]
hoa = { version = "0.1", features = ["jev"] }
```

This checks a request before anything is sent:

```rust
use hoa::jev::types::{RequestOptions, validate_request};

let request = validate_request(
    br#"{"model":"jev-latest","state":"s","questions":{"q":{"type":"noul","instructions":"?"}}}"#,
    RequestOptions::default(),
);
assert!(request.is_ok());
```

Jev's answer types have names of their own: a Noul is the probability that a statement is true, a Choice picks from a list, and a Score is a number on a scale. There is also an experimental Box.

## What you can count on

hoa checks what it sends and what it gets back against the published rules: the pinned Jev contract and the A2A 1.0 specification. If it refuses something, the error tells you which rule was broken.

It hands you Jev's answer exactly as it arrived. It won't round a probability, apply a threshold, or pick a winner for you. Those decisions stay in your code.

When a call fails, hoa tells you how far it got: never sent, unknown, rejected, accepted or completed. It won't quietly retry a call that may already have run, unless you said that call is safe to repeat, so a retry can't charge you for the same question twice without you knowing.

You set every limit: how big a reply can be, how deeply it can nest, how many stream events and connections to allow, and how long to wait. There are no hidden defaults or timeouts. hoa reserves room before it allocates memory, no queue grows without bound, and nothing is dropped silently.

By default, every call opens its own connection. If you make many calls to the same server, turn on reuse with `Connector::pooled` and give it your limits. Requests under different credentials never share a connection.

## The libraries

hoa is split into small crates, so you only compile what you use. The `hoa` crate gathers them behind features and turns none on by default.

| Crate | What it does |
|---|---|
| [`hoa`](https://docs.rs/hoa) | One entry point for the rest, chosen by feature. |
| [`hoa-core`](https://docs.rs/hoa-core) | Shared building blocks: probabilities, confidences, identifiers, limits, how far a call got, kinds of error. |
| [`hoa-codec`](https://docs.rs/hoa-codec) | Reads and writes JSON and streamed events (SSE) within the limits you set. |
| [`hoa-transport`](https://docs.rs/hoa-transport) | Connections, deadlines, retries and HTTP/1.1. |
| [`hoa-jev-types`](https://docs.rs/hoa-jev-types) | Jev's questions, answers, requests and responses, checked against the pinned contract. |
| [`hoa-jev-client`](https://docs.rs/hoa-jev-client) | Calls Jev. |
| [`hoa-a2a-types`](https://docs.rs/hoa-a2a-types) | A2A 1.0 messages and tasks, and the rules for how a task may move from one state to the next. |
| [`hoa-a2a-client`](https://docs.rs/hoa-a2a-client) | Talks to A2A agents, and checks the signature on an agent's card. |
| [`hoa-a2a-server`](https://docs.rs/hoa-a2a-server) | Answers A2A requests inside your own server. You keep control of HTTP and storage. |
| [`hoa-interop`](https://docs.rs/hoa-interop) | Carries a Jev question and its answer between A2A agents. |

None of the crates use `unsafe` code (each is `#![forbid(unsafe_code)]`), and each one's page on docs.rs opens with a worked example.

## Examples

Each example is a small, made-up business run by agents. Each can replay a real recorded run, so you can try it without a key or a network connection, or call Jev live with your own key.

### Countinghouse: an accounts-payable desk

In [Countinghouse](crates/hoa-interop/examples/countinghouse), a clerk sends the day's invoices to an auditor agent over A2A. The auditor asks Jev three questions about each invoice: is it a duplicate, which ledger category does it belong in, and how risky is it. A controller turns those answers into decisions with its own rules and sends what it approved to a treasurer agent, which answers with a payment run. The vendors are made up.

```sh
# Replays a recorded Jev response: no key, no network.
cargo run -p hoa-interop --example countinghouse -- --recorded
# Asks Jev itself, with your TypeSafe API key.
cargo run -p hoa-interop --example countinghouse -- --live KEY_FILE /etc/ssl/certs/ca-certificates.crt
```

The agents share one process, so their A2A messages go through the server's request handler instead of over HTTP.

### Apothecary: a pharmacy network

[Apothecary](crates/hoa-interop/examples/apothecary) covers three regions and uses more of A2A than Countinghouse.

Each regional pharmacy signs its agent card, and the router checks every card against the keys it trusts, so an impostor claiming to be one of them is turned away. A triage agent asks Jev four questions about each prescription in one request: is it complete, how must it be handled, how urgent is it, and should a pharmacist look at a possible interaction or dosing problem.

The router then follows the network's rules. Controlled medicines go only to regions licensed for them, and cold-chain orders only where there is room. A region that keeps patient records inside the region never has its orders sent elsewhere; other orders can be rerouted, without the patient's name. An order Jev flags waits (in A2A's `INPUT_REQUIRED` state) until a pharmacist answers on the same task, and is then either rejected or released and filled. Every fill streams its steps, and the router checks the stream against A2A's rules as it reads it.

The patients, regions, rules and clinical notes are made up, and nothing here is medical advice. Jev only raises flags; the pharmacist decides. The pharmacist's decisions are written into the example so every run comes out the same.

```sh
cargo run -p hoa-interop --example apothecary -- --recorded
```

### Tracewright: an incident review

[Tracewright](crates/hoa-interop/examples/tracewright) works out what caused an outage. It pairs Jev with [vajra](https://github.com/copyleftdev/vajra), a tool that finds structure in logs and gives the same result every time.

A tracer agent asks `vajra-mcp` two questions about the outage's logs, as MCP tool calls. `vajra_cascade` finds the last thing each service did before it first failed. `vajra_drift` shows what changed between a quiet stretch and the incident. An analyst then asks Jev, in one request, what part each chain of failures played (root cause, knock-on effect or unrelated), how likely each is to be the root cause, what kind of cause it was, and how severe the incident was. The desk names the root cause by its own rule, and a scribe agent streams the written review back over A2A, one section at a time.

The logs include a disk alarm that goes off before the real cause. Blaming the earliest failure would blame the disk; the review rules it out.

The logs, services and people are fictional. `--recorded` replays Jev's answer and vajra's replies from a live run, so you need neither a key nor vajra installed; `--live` starts `vajra-mcp` and calls Jev.

```sh
cargo run -p hoa-interop --example tracewright -- --recorded
```

### Strongroom: a bank's lending round

[Strongroom](crates/hoa-interop/examples/strongroom) is a made-up bank's lending desk deciding which of eight business loans to fund. It pairs Jev with [agent-calc](https://github.com/copyleftdev/agent-calc), a calculator for agents that does exact arithmetic.

An intake agent hands over the applications. A quant agent asks agent-calc for each loan's monthly payment and its value to the bank at the bank's cost of funds, to the cent. An analyst then asks Jev three questions about every relationship manager's memo in one request: how likely the borrower is to fall 90 days behind, what the main risk is, and whether the memo shows signs of misrepresentation. A loan Jev flags waits with a credit committee agent (in A2A's `INPUT_REQUIRED` state) until a credit officer answers.

The quant turns Jev's probability into an expected loss and takes it off each loan's value. Most loans are worth less than their expected loss at the rates the borrowers asked for, so instead of declining them the quant prices a counter-offer. The new rate is the lowest whole basis point at which the loan still covers the capital it ties up after expected loss. agent-calc gets close with an IRR, and two exact checks confirm it: the offered rate meets the target and one basis point less does not. A second Jev request asks, for each offer, whether the borrower will accept and how likely they are to default at the higher payment.

A linear program in agent-calc then picks the loans with the most expected value (the chance the borrower accepts times the loan's value after expected loss) within the desk's limits on cash, capital and property lending. The desk doesn't trust the program's floating-point answer on its own: it checks every limit again with exact arithmetic before a scribe agent streams the minutes back.

One memo reports revenue that disagrees with the audited accounts, and the gap turns out to be sales to a company owned by the CEO's brother. Jev flags it and the committee holds it. In the recorded run Jev expects defaults to rise at the higher rates, so two counter-offers are still worth less than nothing. Five loans are left worth funding, and together they would break all three limits. The program drops the office-tower loan, and the desk commits $17.5M to four loans: two at the rates asked and two as counter-offers.

The bank, borrowers, memos and people are fictional. `--recorded` replays Jev's two answers and agent-calc's replies from a live run, so you need neither a key nor agent-calc installed; `--live` runs `agent-calc` and calls Jev.

```sh
cargo run -p hoa-interop --example strongroom -- --recorded
```

## Status

hoa hasn't reached 1.0 yet. Until it does, any change that breaks your code comes with a new minor version, and an automatic check stops a release that breaks the API without one.

- [Compatibility](docs/compatibility.md) lists the protocol versions hoa is pinned to, the Rust version, and the features.
- [Known limitations](docs/known-limitations.md) lists what hoa doesn't do yet, such as HTTP/2, gRPC and push notifications.
- [Conformance](docs/conformance.md) shows how hoa did against the A2A test kits (a2a-tck, and a2a-itk against the official Rust and Python libraries) and in a live run against Jev, all recorded on this release's code.

The project site, with drawings of how the pieces fit and replays of the examples, is at [copyleftdev.github.io/hoa-rs](https://copyleftdev.github.io/hoa-rs/).

## Development

hoa is developed in a private repository that also holds its specification, research and test records. This repository is generated from it at each release, so a pull request here has to be copied over by hand. Issues are welcome.

Some code comments mention the reference model and the differential tests. The reference model is a small Python version of the specification, and the differential tests run it and hoa on the same inputs and require the same answers. Both stay in the development repository.

`make check` runs the formatting and lint checks, the tests and the documentation build. It needs Rust 1.99 (pinned in `rust-toolchain.toml`), plus `cmake` and a C compiler for AWS-LC.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
