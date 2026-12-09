# Compatibility

What HOA 0.1 works with.

## Upstream contracts

Each contract is pinned to a revision, and HOA's checks hold the code to that revision.

| Contract | Pin | Notes |
|---|---|---|
| A2A | v1.0.1 (`3303592`); the wire version is `1.0` | 1.0 only: a 0.3 peer is out of scope. The proto is vendored and re-hashed on every check. |
| Jev System One API | v1, OpenAPI 0.2.0 | `POST /v1/systemone`, `GET /v1/models`. The default selector is `jev-latest`. The last live run was answered by `jev-1.14.0`. |
| JSON canonicalization | RFC 8785 | Agent Card signing payloads. |

## A2A bindings and behaviour

`hoa-a2a-server` provides embeddable handlers: it answers one JSON-RPC request body, and the consumer owns HTTP, routing and persistence. HOA's conformance agent, which is not published, serves them over HTTP/1.1 at `/` and `/jsonrpc`, with its card revalidated by `ETag`.

| | Client (`hoa-a2a-client`) | Server handlers (`hoa-a2a-server`) |
|---|---|---|
| JSON-RPC | over HTTP/1.1 | every request validated before and after the consumer's handler |
| Agent Card | fetch, pick the 1.0 interface, verify JWS signatures | none; `hoa-a2a-types` gives the RFC 8785 signing payload |
| Streaming (SSE) | yes, delivered once the stream ends | yes, framed as the handler produces events |
| HTTP+JSON | no | no |
| gRPC | no | no |
| Push notifications, resubscribe | no | no |

The [conformance report](conformance.md) gives the kits' results.

## Rust

- **MSRV:** 1.99, the only toolchain tested, pinned in [rust-toolchain.toml](../rust-toolchain.toml). Lowering it later is not a breaking change.
- **Platform:** built and tested on Linux x86_64 only.
- **Unsafe:** every HOA crate is `#![forbid(unsafe_code)]`.
- **TLS:** `rustls` 0.23 with the `aws-lc-rs` provider, which builds the AWS-LC C library (it needs `cmake` and a C compiler). The consumer passes its own `rustls::ClientConfig`.
- **Async runtime:** `tokio`, linked only through `hoa-transport`'s `http1` adapter, and so by both clients. The type crates (`hoa-core`, `hoa-jev-types`, `hoa-a2a-types`) link no runtime, transport or TLS crate. The server handlers link no runtime either.

## Features

The facade crate `hoa` has no default features. Each feature builds and passes its tests alone, and no feature of one protocol family compiles the other.

| Feature | Brings in |
|---|---|
| `jev` | Jev types and client, with `hoa::transport` |
| `a2a` | A2A types |
| `a2a-client` | A2A client, with `hoa::transport` |
| `a2a-server` | A2A server handlers |
| `interop` | Jev inference over A2A (envelopes, artifacts, adapters). Implies `jev` and `a2a`. |
| `http1` | the HTTP/1.1 adapter of `hoa-transport` |
| `sse` | `hoa::codec` (SSE framing) |
| `tracing` | events through the `tracing` crate. When it is off, no tracing crate is compiled. |
| `recorded` | `hoa::transport::Connector::recorded`: one recorded HTTP/1.1 response, no socket, for benchmarks and tests. Implies the HTTP/1.1 adapter. |
| `http2`, `grpc` | `hoa::transport` only; no HTTP/2 or gRPC code yet |
| `simd-json` | `hoa::codec` only; no SIMD decoder |
| `experimental-box` | Jev Box questions and answers. Experimental, outside the SemVer guarantee. |

## Versioning

HOA follows SemVer. Every library crate's public API is compared with the baseline of its version using cargo-semver-checks, and a breaking change without the version bump it requires is refused. 0.1.0 is the first release on crates.io. Below 1.0, a breaking change takes a minor bump. No crate becomes 1.0 until each release item cites a recorded run. See [known limitations](known-limitations.md).
