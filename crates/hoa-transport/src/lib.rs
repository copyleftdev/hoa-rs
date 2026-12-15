//! Connection pool, executor, deadlines, permits and the retry classifier.
//!
//!
//! The transport-independent core is the error map, the retry classifier, the executor state
//! machine, the connection pool's bookkeeping and the timeout classes. The `http1` module (feature
//! `http1`) drives them over HTTP/1.1 with tokio and rustls. There each exchange opens its own
//! connection, unless the caller turns on reuse with `Connector::pooled`. Every bound is the
//! caller's: there are no default limits or timeouts.
//!
//! # Example
//!
//! The retry classifier never resends a call that may already have run unless that call is
//! idempotent or the caller opted it in. Credentials never print.
//!
//! ```
//! use hoa_core::ExecutionCertainty::{NotTransmitted, Unknown};
//! use hoa_transport::credentials::Credentials;
//! use hoa_transport::error_map::RetryClass::Eligible;
//! use hoa_transport::retry::{Operation, ResendPolicy, may_resend};
//!
//! let none = ResendPolicy::NONE;
//! // Nothing left the process: anything may be resent.
//! assert!(may_resend(Operation::JevInfer, NotTransmitted, Eligible, none));
//! // Bytes left and no answer came back. A Jev inference may have run and been billed...
//! assert!(!may_resend(Operation::JevInfer, Unknown, Eligible, none));
//! // ...so only the caller's explicit policy resends it. Reading a task is idempotent.
//! assert!(may_resend(Operation::JevInfer, Unknown, Eligible, none.allow(Operation::JevInfer)));
//! assert!(may_resend(Operation::GetTask, Unknown, Eligible, none));
//!
//! let key = Credentials::bearer("sk-not-a-real-key").map_err(|_| "invalid token")?;
//! assert!(!format!("{key:?}").contains("sk-not-a-real-key"));
//! # Ok::<(), &str>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

pub mod credentials;
pub mod error_map;
pub mod executor;
#[cfg(feature = "http1")]
pub mod http1;
pub mod pool;
pub mod retry;
pub mod timeout;

#[cfg(test)]
mod tests;
