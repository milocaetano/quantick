//! The error a gateway start, a scope grant or an identity draw returns.
//!
//! Display is the sentence the panel or the log shows, so a caller that shows
//! it needs no translation.

use std::fmt;

/// Why the gateway, its seat or the process identity could not be set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayError {
    /// A request the current state or the configured limits refuse.
    Invalid(String),
    /// The operating system could not supply entropy; carries its message.
    Entropy(String),
    /// A socket, a descriptor or another local resource failed; the whole
    /// sentence says which and that access remains off.
    Unavailable(String),
}

impl GatewayError {
    /// A request the current state or the limits refuse.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// A local resource that failed, with the sentence to show.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable(reason.into())
    }
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) | Self::Entropy(message) | Self::Unavailable(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for GatewayError {}
