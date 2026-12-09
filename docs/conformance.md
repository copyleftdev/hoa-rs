# Conformance

A snapshot for this release, labelled live: each kit ran at a pinned revision against HOA's conformance agent and client, built from the sources of this release. The run records are kept in HOA's development repository.

## a2a-tck

Revision `5e6f37c2d38e`, run 2026-12-09, binding JSONRPC, status **passed**. The kit's own scores are MUST 79.5% and overall 80.2%; they count the bindings HOA does not serve as not passed.

| Transport | Passed | Failed | Skipped | Total |
|---|---|---|---|---|
| agent_card | 9 | 0 | 2 | 11 |
| grpc | 0 | 0 | 72 | 72 |
| http_json | 3 | 0 | 79 | 82 |
| jsonrpc | 83 | 0 | 16 | 99 |

Requirements the kit could not decide, by its own classification:

- must manual (7): `AUTH-TLS-001`, `BIND-CUSTOM-002`, `CARD-CLIENT-001`, `CARD-SIGN-001`, `CARD-SIGN-002`, `CARD-SIGN-003`, `CARD-SIGN-004`
- must not tested (17): `AUTH-INTASK-001`, `AUTH-INTASK-002`, `AUTH-INTASK-003`, `AUTH-INTASK-004`, `AUTH-SCOPE-001`, `AUTH-SCOPE-002`, `AUTH-SCOPE-003`, `AUTH-SERVER-002`, `BIND-EQUIV-001`, `BIND-EQUIV-002`, `BIND-EQUIV-003`, `BIND-EQUIV-004`, `GRPC-SVC-003`, `HTTP_JSON-FMT-001`, `VER-CLIENT-001`, `VER-CLIENT-002`, `VER-SERVER-001`

## a2a-itk

Revision `604239c697f0`, run 2026-12-09, status **passed**. Peers: python_v10 (a2a-python `30c76b0d25a1`), rust_v10 (a2a-rs `083fda015eb4`).

| Scenario | Behaviour | Streaming | Protocols | Passed |
|---|---|---|---|---|
| HOA - star - send message - non-streaming | send_message | no | jsonrpc | yes |
| HOA - star - send message - streaming | send_message | yes | jsonrpc | yes |

Not covered: transport grpc, transport http_json, behavior push_notification, behavior resubscribe.

## Live Jev

On 2026-12-09, one request with the selector `jev-latest` was answered by `jev-1.14.0` and passed validation.
