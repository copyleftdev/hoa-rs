# Known limitations

What HOA does not do. Each entry is tracked in HOA's development repository and leaves this page when it is fixed.

## Transport and bindings

- No HTTP/2. The `http2` feature only selects `hoa-transport`; every Jev and A2A call goes over HTTP/1.1 (`http1`).
- No A2A gRPC binding, as client or server. The `grpc` feature only selects `hoa-transport`.
- The A2A HTTP+JSON binding is not served. HOA's agent serves JSON-RPC and the agent card.
- No push notifications and no resubscribe. The RPCs are mapped, but nothing delivers a notification.
- The A2A client reads a streaming response to its end before delivering events, so a consumer sees no event until the stream closes. The decoders themselves are incremental.
- A TLS client needs the consumer's own `rustls` dependency, because the `hoa` facade does not re-export it.

## Protocols

- A2A 1.0 only. The client uses only 1.0 interfaces from a card. The agent refuses a request without an `A2A-Version` header with `-32009`, because an absent or empty header means 0.3 (§3.6.2).
- A2A's spec disagrees with itself on when a task stream closes. HOA closes a send stream at a terminal or interrupted state, and keeps a subscription open until a terminal state.
- Jev token limits are reported, not enforced: HOA has no tokenizer, so Jev refuses a request that is over its limit.
- The interop envelope identifier `urn:hoa:jev:inference-request:1` is provisional.
- `CapabilityDescriptor` and `CorrelationContext` are not built.
- Box answers are experimental, behind `experimental-box`, and outside the SemVer gate.

## Features and performance

- The `simd-json` feature only selects `hoa-codec`; every decode uses the scalar decoder.
- Performance is measured on one pinned machine, with a reserved cache group, and only as local overhead, on a recorded transport with no socket. No networked figure exists.

## Release

- 0.1.0 is pre-1.0: a breaking change takes a minor bump. 1.0 waits for every release item to cite a run of its sources, including a benchmark run on a quiet machine.
