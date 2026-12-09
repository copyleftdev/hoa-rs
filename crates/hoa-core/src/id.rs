//! Typed identifiers (RFC-0005). Non-empty, held exactly as given.

use core::fmt;

/// Why a string is not a valid identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdError {
    /// The identifier is empty.
    Empty,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("identifier is empty")
    }
}

impl core::error::Error for IdError {}

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Box<str>);

        impl $name {
            /// Accept a non-empty identifier, unchanged.
            ///
            /// # Errors
            /// [`IdError::Empty`] for an empty string.
            pub fn try_new(value: &str) -> Result<Self, IdError> {
                if value.is_empty() {
                    return Err(IdError::Empty);
                }
                Ok(Self(Box::from(value)))
            }

            /// The identifier as given.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id_type!(
    /// A Jev model name: an alias such as `jev-latest` or a version such as `jev-1.14.0`.
    ModelId
);

/// The name a request gives one question; the response answers under the same name. Any
/// string, including the empty one: the contract sets no rule on question names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuestionId(Box<str>);

impl QuestionId {
    /// Take a question name unchanged.
    #[must_use]
    pub fn new(value: &str) -> Self {
        Self(Box::from(value))
    }

    /// The name as given.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for QuestionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_text_and_refuses_empty() {
        assert_eq!(
            ModelId::try_new("jev-latest").unwrap().as_str(),
            "jev-latest"
        );
        assert_eq!(QuestionId::new(" q ").as_str(), " q ");
        assert_eq!(QuestionId::new("").as_str(), "");
        assert_eq!(ModelId::try_new(""), Err(IdError::Empty));
    }
}
