//! Optional Jev-over-A2A inference envelopes and adapters; the only crate that depends on both
//! families (RFC-0014).
//!
//! The envelope and the result artifact are HOA's own, not an official A2A extension.
//! [`envelope::find`] applies the identification rule to a message's parts (HOA-037, HOA-039);
//! [`artifact::encode`] carries what the Jev client returned as an A2A `Artifact`, and
//! [`artifact::decode`] reads one back (HOA-038). Both agree byte for byte with
//! `tools/ref/interop.py`. [`service::InferenceServiceAdapter`] is the A2A handler that calls
//! Jev only for an envelope; [`client::InferenceClientAdapter`] sends one and reads the result.
//!
//! # Example
//!
//! A Jev response crosses A2A as an `Artifact` and comes back as the same validated response:
//! the same members in wire order and every number's text, in compact form. Nothing is
//! summarised on the way.
//!
//! ```
//! use hoa_interop::artifact;
//! use hoa_jev_types::{RequestOptions, validate_request, validate_response};
//!
//! let request = validate_request(
//!     br#"{"model":"jev-latest","state":"I was charged twice.",
//!          "questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}"#,
//!     RequestOptions::default(),
//! )?;
//! let body = concat!(r#"{"model":"jev-1.14.0","answers":{"billing":{"type":"noul","noul":0.98}},"#,
//!                    r#""usage":{"input_tokens":120,"output_tokens":12}}"#).as_bytes();
//! let response = validate_response(&request, body.to_vec(), 1 << 20)?;
//!
//! let carried = artifact::encode("req-1", &Ok(response))?;
//! let decoded = artifact::decode(&carried)?;
//! let back = decoded.response(&request, 1 << 20).ok_or("no response in the artifact")??;
//! assert_eq!(back.model().as_str(), "jev-1.14.0");
//! assert_eq!(back.raw(), body);
//! # Ok::<(), Box<dyn core::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

pub mod artifact;
mod b64;
pub mod client;
pub mod envelope;
pub mod service;

use alloc::boxed::Box;
use core::fmt;

use hoa_core::ErrorKind;

/// HOA's namespace for its interop identifiers; any identifier in it other than the one a codec
/// knows is refused with [`ErrorKind::UnsupportedVersion`] (HOA-039).
pub const NAMESPACE: &str = "urn:hoa:jev:";

/// Why an envelope or an artifact was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InteropError {
    /// An identifier in HOA's namespace that this version does not know, as received.
    UnsupportedVersion(Box<str>),
    /// A message holds more than one envelope.
    EnvelopeDuplicate,
    /// An envelope breaks its schema's shape.
    EnvelopeShape,
    /// An artifact is not a result artifact's shape.
    ArtifactShape,
}

impl InteropError {
    /// The HOA error kind (RFC-0013).
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::UnsupportedVersion(_) => ErrorKind::UnsupportedVersion,
            Self::EnvelopeDuplicate | Self::EnvelopeShape | Self::ArtifactShape => {
                ErrorKind::Validation
            }
        }
    }
}

impl fmt::Display for InteropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(id) => write!(f, "unsupported identifier {id}"),
            Self::EnvelopeDuplicate => f.write_str("more than one inference envelope"),
            Self::EnvelopeShape => f.write_str("inference envelope breaks its schema"),
            Self::ArtifactShape => f.write_str("not a Jev result artifact"),
        }
    }
}

impl core::error::Error for InteropError {}
