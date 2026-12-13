//! The error a gateway start, a scope grant or an identity draw returns.
//!
//! Display is the sentence the panel or the log shows, so a caller that shows
//! it needs no translation.

/// Why the gateway, its seat or the process identity could not be set up.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GatewayError {
    /// A request the current state or the configured limits refuse.
    #[error("{0}")]
    Invalid(String),
    /// The operating system could not supply entropy; carries its message.
    #[error("{0}")]
    Entropy(String),
    /// A socket, a descriptor or another local resource failed; the whole
    /// sentence says which and that access remains off.
    #[error("{0}")]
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
