//! The error a source configuration check returns.
//!
//! Display is the sentence the trader, the log or the control plane reads, so
//! a caller that shows it needs no translation.

/// Why a source configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    /// A value breaks the rule of its field; carries the rule's wording.
    #[error("{0}")]
    Invalid(String),
}

impl SourceError {
    /// A value that breaks the rule of its field.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }
}
