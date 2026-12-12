//! The error a configuration or manifest check returns.
//!
//! Display is the sentence the trader, the log or the control plane reads, so
//! a caller that shows it needs no translation.

use std::fmt;

/// Why a source configuration or plugin manifest was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// A value breaks the rule of its field; carries the rule's wording.
    Invalid(String),
}

impl SourceError {
    /// A value that breaks the rule of its field.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for SourceError {}
