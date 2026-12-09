//! Jev System One questions, answers, requests and responses, validated against the pinned
//! contract (RFC-0005, RFC-0006; HOA-009..HOA-015).
//!
//! This is an independent, unofficial crate. TypeSafe makes Jev and its System One API; it
//! didn't write this crate and doesn't endorse or support it. Calling Jev needs your own
//! TypeSafe API key.
//!
//! Validation follows `tools/ref/jev.py` check for check and in the same order, and
//! `tools/rust_diff.py` holds the two equal. Nothing is repaired: a refusal names the
//! reference's code, and a refused response hands its raw bytes back.
//!
//! # Example
//!
//! Validate a request before it is sent, then check the response against it. The answer keeps
//! the probability as received, and the response names both the selector asked for and the
//! versioned model that answered.
//!
//! ```
//! use hoa_jev_types::{Answer, RequestOptions, validate_request, validate_response};
//!
//! let request = validate_request(
//!     br#"{"model":"jev-latest","state":"I was charged twice.",
//!          "questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}"#,
//!     RequestOptions::default(),
//! )?;
//! let body = br#"{"model":"jev-1.14.0","answers":{"billing":{"type":"noul","noul":0.98}},
//!                 "usage":{"input_tokens":120,"output_tokens":12}}"#;
//! let response = validate_response(&request, body.to_vec(), 1 << 20)?;
//! assert_eq!(response.requested().as_str(), "jev-latest");
//! assert_eq!(response.model().as_str(), "jev-1.14.0");
//! for (question, answer) in response.answers() {
//!     let Answer::Noul { noul } = answer else { unreachable!() };
//!     assert_eq!((question.as_str(), noul.get()), ("billing", 0.98));
//! }
//!
//! // An answer the request did not ask for is refused, with the bytes kept.
//! let wrong = br#"{"model":"jev-1.14.0","answers":{"tone":{"type":"noul","noul":0.5}},
//!                  "usage":{"input_tokens":1,"output_tokens":1}}"#;
//! let refused = validate_response(&request, wrong.to_vec(), 1 << 20).unwrap_err();
//! assert_eq!(&*refused.raw, &wrong[..]);
//! # Ok::<(), Box<dyn core::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

mod refusal;
mod request;
mod response;
mod shape;

pub use refusal::{Code, Refusal, ResponseRefusal};
pub use request::{Question, Request, RequestOptions, validate_request};
pub use response::{Answer, Response, validate_response};

#[cfg(feature = "experimental-box")]
pub use response::BoxEdges;

#[cfg(test)]
mod tests {
    use super::*;
    use hoa_core::ExecutionCertainty;

    #[test]
    fn refused_request_is_not_transmitted() {
        let refusal = validate_request(b"{\"model\":\"\"}", RequestOptions::default()).unwrap_err();
        assert_eq!(refusal.code, Code::ModelMissing);
        assert_eq!(
            refusal.request_certainty(),
            ExecutionCertainty::NotTransmitted
        );
    }

    #[test]
    fn refused_response_keeps_raw_bytes_and_values_are_exact() {
        let request = validate_request(
            br#"{"model":"jev-latest","state":"s","questions":{"q":{"type":"noul"}}}"#,
            RequestOptions::default(),
        )
        .unwrap();
        assert!(request.document().get("state").is_some());
        assert_eq!(request.questions().count(), 1);
        let bad = br#"{"model":"jev-1.14.0","usage":{"input_tokens":1,"output_tokens":1},"answers":{"q":{"type":"noul","noul":1.0000001}}}"#;
        let refused = validate_response(&request, bad.to_vec(), bad.len()).unwrap_err();
        assert_eq!(refused.refusal.code, Code::ProbabilityOutOfRange);
        assert_eq!(&*refused.raw, &bad[..]);
        let good = br#"{"model":"jev-1.14.0","usage":{"input_tokens":1,"output_tokens":1},"answers":{"q":{"type":"noul","noul":0.30000000000000004}}}"#;
        let response = validate_response(&request, good.to_vec(), good.len()).unwrap();
        assert_eq!(response.requested().as_str(), "jev-latest");
        assert_eq!(response.model().as_str(), "jev-1.14.0");
        assert_eq!(response.raw(), &good[..]);
        let (_, Answer::Noul { noul }) = response.answers().next().unwrap() else {
            panic!()
        };
        assert_eq!(noul.get().to_bits(), (0.1f64 + 0.2).to_bits());
    }

    #[test]
    fn box_needs_the_capability() {
        let raw = br#"{"model":"m","state":"s","questions":{"b":{"type":"box"}}}"#;
        let refused = validate_request(raw, RequestOptions::default()).unwrap_err();
        assert_eq!(refused.code, Code::ExperimentalDisabled);
        #[cfg(feature = "experimental-box")]
        assert!(
            validate_request(
                raw,
                RequestOptions {
                    experimental_box: true
                }
            )
            .is_ok()
        );
    }
}
