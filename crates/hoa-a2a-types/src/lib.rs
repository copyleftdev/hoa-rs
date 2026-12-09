//! A2A 1.0 objects, validation and the task lifecycle validator, built from the pinned specification (RFC-0007, RFC-0008).
//!
//! HOA speaks A2A 1.0 only (OQ-05, default). [`lifecycle`] holds the task states and the
//! transition validator; [`stream`] checks the shape of a task stream as it arrives; [`schema`]
//! is the wire schema derived from the pinned proto, and [`wire`] validates objects against it
//! and encodes them back unchanged. [`operations`] maps every RPC to its method, route and gate; [`signing`] is what an Agent
//! Card signature covers.
//!
//! # Example
//!
//! A wire object is validated against the pinned schema and encodes back to its exact bytes,
//! members HOA does not know included. The lifecycle refuses only what A2A forbids, and names
//! the clause.
//!
//! ```
//! use hoa_a2a_types::lifecycle::{TaskState, validate_transition};
//! use hoa_a2a_types::wire::A2aObject;
//! use hoa_core::ResourceLimits;
//!
//! // The caller's bounds; these are the Jev request's.
//! let limits = ResourceLimits::JEV_REQUEST;
//! let raw = br#"{"id":"t1","contextId":"c1","status":{"state":"TASK_STATE_WORKING"}}"#;
//! let task = A2aObject::decode("Task", raw, limits)?;
//! assert_eq!(task.encode(), raw.to_vec());
//! assert!(A2aObject::decode("Task", br#"{"id":7}"#, limits).is_err());
//!
//! assert!(validate_transition(TaskState::Working, TaskState::Completed).is_ok());
//! let refused = validate_transition(TaskState::Completed, TaskState::Working).unwrap_err();
//! println!("{} ({})", refused.diagnostic(), refused.id()); // a terminal state has no exit
//! # Ok::<(), hoa_a2a_types::wire::WireError>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

pub mod lifecycle;
pub mod operations;
pub mod schema;
pub mod signing;
pub mod stream;
pub mod wire;
