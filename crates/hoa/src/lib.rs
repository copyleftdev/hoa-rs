//! Optional facade over the HOA crates (RFC-0002). Each module exists only with its feature.
//!
//! HOA is an independent project. It is not an official A2A SDK, and TypeSafe, which makes Jev
//! and its System One API, didn't write it and doesn't endorse or support it.
//!
//! There are no default features: name the families you link. `jev` brings the Jev types and
//! client; `a2a`, `a2a-client` and `a2a-server` bring A2A; `interop` joins the two. A feature of
//! one family never compiles a crate of the other. Each crate's own page has a worked example;
//! the [compatibility notes] list every feature and what it brings.
//!
//! [compatibility notes]: https://github.com/copyleftdev/hoa-rs/blob/main/docs/compatibility.md
//!
//! ```toml
//! [dependencies]
//! hoa = { version = "0.1", features = ["jev"] }
//! ```
//!
//! ```
//! # #[cfg(feature = "jev")]
//! # {
//! use hoa::jev::types::{RequestOptions, validate_request};
//!
//! let request = validate_request(
//!     br#"{"model":"jev-latest","state":"s","questions":{"q":{"type":"noul","instructions":"?"}}}"#,
//!     RequestOptions::default(),
//! );
//! assert!(request.is_ok());
//! # }
//! ```

#![forbid(unsafe_code)]

/// Bounded primitives shared by every family.
#[cfg(any(feature = "jev", feature = "a2a"))]
pub use hoa_core as core;

/// Jev System One types and client.
#[cfg(feature = "jev")]
pub mod jev {
    pub use hoa_jev_client as client;
    pub use hoa_jev_types as types;
}

/// A2A 1.0 types, client and server handlers.
#[cfg(feature = "a2a")]
pub mod a2a {
    #[cfg(feature = "a2a-client")]
    pub use hoa_a2a_client as client;
    #[cfg(feature = "a2a-server")]
    pub use hoa_a2a_server as server;
    pub use hoa_a2a_types as types;
}

/// Transport: credentials, limits, targets, connectors, pooling, retry and deadlines. With
/// `http1` (and so with `jev` or `a2a-client`), its async HTTP/1.1 adapter too; with `recorded`,
/// `Connector::recorded`, which answers one recorded response and opens no socket.
#[cfg(any(
    feature = "jev",
    feature = "a2a-client",
    feature = "http1",
    feature = "http2",
    feature = "grpc",
    feature = "tracing",
    feature = "recorded"
))]
pub use hoa_transport as transport;

/// Streaming codecs: SSE framing.
#[cfg(any(feature = "sse", feature = "simd-json"))]
pub use hoa_codec as codec;

/// Jev-over-A2A adapters.
#[cfg(feature = "interop")]
pub use hoa_interop as interop;
