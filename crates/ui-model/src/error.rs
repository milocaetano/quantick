//! The one error the model's fallible calls return, by cause.
//!
//! Display reproduces the message the trader, the control plane or a log
//! reads, so a caller that shows it needs no translation.

use std::fmt;

/// Why a model call or a host call it drives failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// The input breaks a rule of the model; carries the rule's wording.
    Invalid(String),
    /// The host (a store, the shell, a worker) failed the request.
    Host(String),
    /// A wire body did not build or parse; carries the reason.
    Protocol(String),
}

impl ModelError {
    /// An input that breaks a rule of the model.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// A host call that failed.
    pub fn host(reason: impl Into<String>) -> Self {
        Self::Host(reason.into())
    }

    /// A wire body that did not build or parse.
    pub fn protocol(reason: impl Into<String>) -> Self {
        Self::Protocol(reason.into())
    }
}

impl ModelError {
    /// The message, without allocating.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Invalid(text) | Self::Host(text) | Self::Protocol(text) => text,
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ModelError {}

impl From<quantick_stores::StoreError> for ModelError {
    fn from(error: quantick_stores::StoreError) -> Self {
        Self::Host(error.to_string())
    }
}

impl From<quantick_session::error::SessionError> for ModelError {
    fn from(error: quantick_session::error::SessionError) -> Self {
        Self::Host(error.to_string())
    }
}

#[cfg(test)]
impl From<&str> for ModelError {
    fn from(reason: &str) -> Self {
        Self::Host(reason.to_string())
    }
}

#[cfg(test)]
impl From<String> for ModelError {
    fn from(reason: String) -> Self {
        Self::Host(reason)
    }
}
