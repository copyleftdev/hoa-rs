//! Bounded primitives shared by every HOA crate: probabilities, confidences, identifiers,
//! resource limits, execution certainty, error kinds, and strict JSON decoding (RFC-0002, RFC-0011, RFC-0012,
//! RFC-0013).
//!
//! # Example
//!
//! Values are checked, never clamped. JSON keeps each number's text as it arrived. Certainty
//! follows only from what an attempt proved.
//!
//! ```
//! use hoa_core::json::{self, Value};
//! use hoa_core::{Evidence, ExecutionCertainty, Probability, ResourceLimits, ResponseEvidence};
//!
//! assert!(Probability::try_new(0.25).is_ok());
//! assert!(Probability::try_new(1.5).is_err()); // refused, not clamped to 1
//!
//! let doc = json::decode(br#"{"p":0.10000000000000001}"#, ResourceLimits::JEV_REQUEST)?;
//! let Value::Object(object) = doc else { unreachable!() };
//! let Some(Value::Number(p)) = object.get("p") else { unreachable!() };
//! assert_eq!(p.text(), "0.10000000000000001"); // the digits as received
//!
//! // Bytes left, nothing came back: the remote may have acted, so no resend without a policy.
//! let certainty = ExecutionCertainty::from_evidence(Evidence {
//!     wrote: true,
//!     response: ResponseEvidence::None,
//! });
//! assert_eq!(certainty, ExecutionCertainty::Unknown);
//! assert!(!certainty.resend_without_policy());
//! # Ok::<(), hoa_core::json::DecodeError>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

mod cancel;
mod certainty;
mod error;
mod id;
pub mod json;
mod limits;
mod value;

pub use cancel::{CancelEvidence, CancelOutcome};
pub use certainty::{Evidence, ExecutionCertainty, ResponseEvidence};
pub use error::ErrorKind;
pub use id::{IdError, ModelId, QuestionId};
pub use limits::ResourceLimits;
pub use value::{Confidence, Probability, ValueError};
