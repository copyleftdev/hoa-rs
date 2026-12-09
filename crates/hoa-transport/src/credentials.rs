//! Credentials (RFC-0020, HOA-050). The secret never appears in `Debug` or `Display` output, in
//! an error, or anywhere HOA renders a value: its only reader is the code that writes the
//! `Authorization` header, and that header is marked sensitive.

use alloc::string::String;
use core::fmt;

use secrecy::{ExposeSecret, SecretString};

/// An `Authorization` header value the consumer supplied.
pub struct Credentials {
    authorization: SecretString,
}

/// Why a token was refused. It never carries any part of the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialError {
    /// The token is empty.
    Empty,
    /// The token holds a byte outside visible ASCII (a space, a control byte such as CR or LF,
    /// or a non-ASCII byte), which could split or forge a header.
    InvalidByte,
}

impl Credentials {
    /// `Authorization: Bearer TOKEN`.
    ///
    /// # Errors
    /// `Empty`, or `InvalidByte` for anything but visible ASCII.
    pub fn bearer(token: &str) -> Result<Self, CredentialError> {
        if token.is_empty() {
            return Err(CredentialError::Empty);
        }
        if !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(CredentialError::InvalidByte);
        }
        let mut value = String::with_capacity(token.len() + 7);
        value.push_str("Bearer ");
        value.push_str(token);
        Ok(Self {
            authorization: SecretString::from(value),
        })
    }

    /// The header value, for the header writer only.
    #[cfg_attr(not(feature = "http1"), allow(dead_code))]
    pub(crate) fn authorization(&self) -> &str {
        self.authorization.expose_secret()
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}
