//! Jev System One execution over the HOA transport (RFC-0005, RFC-0009).
//!
//! This is an independent, unofficial crate. TypeSafe makes Jev and its System One API; it
//! didn't write this crate and doesn't endorse or support it. Calling Jev needs your own
//! TypeSafe API key.
//!
//! [`JevClient::infer`] validates the request first, so a refused request is never sent. It
//! sends the exact bytes it validated, and returns either the validated [`Response`], which
//! keeps the selector, the returned model, the usage and the raw bytes, or a [`JevError`]. The
//! error keeps the raw bytes it has (up to `max_response_bytes`), the status, `Retry-After`, and
//! what the attempt proved about execution. The client never resends anything itself; the
//! retry classifier decides that (RFC-0013).
//!
//! # Example
//!
//! The caller brings the TLS configuration and every bound: HOA ships no default limits or
//! timeouts (OQ-09). On failure, [`JevError::certainty`] says whether Jev may have run (and
//! billed) the inference, so the caller can decide whether to resend.
//!
//! ```no_run
//! use std::sync::Arc;
//!
//! use hoa_core::ExecutionCertainty;
//! use hoa_jev_client::JevClient;
//! use hoa_jev_types::{Answer, RequestOptions};
//! use hoa_transport::credentials::Credentials;
//! use hoa_transport::http1::Limits;
//!
//! const REQUEST: &[u8] = br#"{"model":"jev-latest","state":"I was charged twice.",
//!     "questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}"#;
//!
//! async fn billing(tls: Arc<rustls::ClientConfig>, key: &str, limits: Limits) -> Option<f64> {
//!     let client = JevClient::new(tls, Credentials::bearer(key).ok()?, limits);
//!     match client.infer(REQUEST, RequestOptions::default()).await {
//!         Ok(response) => response.answers().find_map(|(_, answer)| match answer {
//!             Answer::Noul { noul } => Some(noul.get()),
//!             _ => None,
//!         }),
//!         Err(error) => {
//!             // NotTransmitted: Jev cannot have run it. Unknown: it may have; a resend could
//!             // bill twice. The raw bytes, status and model are kept on the error.
//!             let _may_have_run = error.certainty == ExecutionCertainty::Unknown;
//!             None
//!         }
//!     }
//! }
//! ```

#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;

use hoa_core::json::{self, Object, Value};
use hoa_core::{ErrorKind, Evidence, ExecutionCertainty, ModelId, ResourceLimits};
use hoa_jev_types::{Refusal, RequestOptions, Response, validate_request, validate_response};
use hoa_transport::credentials::Credentials;
use hoa_transport::error_map::{self, RawCode, Source};
use hoa_transport::http1::{Connector, Failure, HttpError, Limits, Method, Outgoing, Target};
use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};

/// TypeSafe's direct route (RFC-0022): `https://api.typesafe.ai/v1/systemone`.
#[must_use]
pub fn typesafe_direct() -> Target {
    let key = PoolKey {
        scheme: Scheme::Https,
        host: "api.typesafe.ai".into(),
        port: 443,
        tls: TlsProfile(0),
        credential: CredentialScope(0),
    };
    Target {
        key,
        path: "/v1/systemone".into(),
    }
}

/// A Jev client. Its `Debug` output never shows the credentials (HOA-050).
#[derive(Debug)]
pub struct JevClient {
    connector: Connector,
    target: Target,
    credentials: Credentials,
    limits: Limits,
}

/// A failed inference. Nothing in it reveals the credentials.
#[derive(Clone, Debug, PartialEq)]
pub struct JevError {
    /// The HOA error kind.
    pub kind: ErrorKind,
    /// What the attempt proved about execution.
    pub certainty: ExecutionCertainty,
    /// The HTTP status, if headers arrived.
    pub status: Option<u16>,
    /// `Retry-After`, exactly as received.
    pub retry_after: Option<String>,
    /// The transport failure, if that is what ended it.
    pub failure: Option<Failure>,
    /// The contract rule broken, if the request or response was refused.
    pub refusal: Option<Box<Refusal>>,
    /// The selector the request named, once the request validated.
    pub requested: Option<ModelId>,
    /// The model the response body names, exactly as received, when the body is a JSON object
    /// with a non-empty string `model` (HOA-016).
    pub model: Option<ModelId>,
    /// The response body's `usage` object, exactly as received, when it has one (HOA-016).
    pub usage: Option<Box<Object>>,
    /// Response bytes received, exactly, never more than `max_response_bytes` (HOA-017).
    pub raw: Box<[u8]>,
}

impl JevError {
    fn new(kind: ErrorKind, certainty: ExecutionCertainty) -> Self {
        Self {
            kind,
            certainty,
            status: None,
            retry_after: None,
            failure: None,
            refusal: None,
            requested: None,
            model: None,
            usage: None,
            raw: Box::new([]),
        }
    }
}

const fn transport_kind(failure: Failure) -> ErrorKind {
    match failure {
        Failure::InvalidTarget => ErrorKind::Validation,
        Failure::Connect | Failure::Tls | Failure::Protocol => ErrorKind::Transport,
        Failure::Timeout(_) => ErrorKind::DeadlineExceeded,
        Failure::ResponseTooLarge { .. } => ErrorKind::ResourceExhausted,
    }
}

impl JevClient {
    /// A client for TypeSafe's direct route over the consumer's TLS configuration.
    #[must_use]
    pub fn new(tls: Arc<rustls::ClientConfig>, credentials: Credentials, limits: Limits) -> Self {
        Self::with_target(Connector::tls(tls), typesafe_direct(), credentials, limits)
    }

    /// A client for another target, such as a local test server.
    #[must_use]
    pub const fn with_target(
        connector: Connector,
        target: Target,
        credentials: Credentials,
        limits: Limits,
    ) -> Self {
        Self {
            connector,
            target,
            credentials,
            limits,
        }
    }

    /// Validates `raw`, sends it, and validates the response against it.
    ///
    /// # Errors
    /// A [`JevError`]: a refused request (`Validation`, `NotTransmitted`), a transport failure,
    /// an upstream error status mapped by RFC-0013, or a response that broke the contract.
    pub async fn infer(&self, raw: &[u8], options: RequestOptions) -> Result<Response, JevError> {
        let request = validate_request(raw, options).map_err(|refusal| JevError {
            refusal: Some(Box::new(refusal)),
            ..JevError::new(ErrorKind::Validation, ExecutionCertainty::NotTransmitted)
        })?;
        let requested = Some(request.model().clone());
        let out = Outgoing {
            method: Method::Post,
            target: &self.target,
            body: raw,
            content_type: Some("application/json"),
            credentials: Some(&self.credentials),
            headers: &[],
        };
        let got = self
            .connector
            .exchange(out, self.limits)
            .await
            .map_err(|e| failed(e, requested.clone()))?;
        if got.status != 200 {
            let response = error_map::jev_evidence(got.status);
            let (model, usage) = identity(&got.body, self.limits.max_response_bytes.get());
            return Err(JevError {
                status: Some(got.status),
                model,
                usage,
                retry_after: got.retry_after,
                requested,
                raw: got.body.into_boxed_slice(),
                ..JevError::new(
                    error_map::to_error(Source::Jev, RawCode::Http(got.status)).kind,
                    ExecutionCertainty::from_evidence(Evidence {
                        wrote: true,
                        response,
                    }),
                )
            });
        }
        validate_response(&request, got.body, self.limits.max_response_bytes.get()).map_err(
            |refused| {
                // The validator already took model and usage from the body it decoded (#64).
                JevError {
                    status: Some(200),
                    refusal: Some(Box::new(refused.refusal)),
                    requested,
                    model: refused.model,
                    usage: refused.usage,
                    raw: refused.raw,
                    ..JevError::new(ErrorKind::Validation, ExecutionCertainty::Unknown)
                }
            },
        )
    }
}

/// The model and usage an HTTP error body carries, exactly as received (HOA-016); a refused 200
/// body's come from the validator instead. Jev's error page
/// does not say whether an error body carries them (F-18), so they are kept when present and
/// `None` otherwise; nothing is inferred, and the requested selector is never copied in.
fn identity(raw: &[u8], max_bytes: usize) -> (Option<ModelId>, Option<Box<Object>>) {
    let limits = ResourceLimits {
        max_bytes,
        ..ResourceLimits::JEV_REQUEST
    };
    let Ok(Value::Object(document)) = json::decode(raw, limits) else {
        return (None, None);
    };
    let model = match document.get("model") {
        Some(Value::String(m)) if !m.is_empty() => ModelId::try_new(m).ok(),
        _ => None,
    };
    let usage = match document.get("usage") {
        Some(Value::Object(u)) => Some(Box::new(u.clone())),
        _ => None,
    };
    (model, usage)
}

fn failed(e: HttpError, requested: Option<ModelId>) -> JevError {
    JevError {
        status: e.status,
        failure: Some(e.failure),
        requested,
        raw: e.partial.into_boxed_slice(),
        ..JevError::new(transport_kind(e.failure), e.certainty)
    }
}
