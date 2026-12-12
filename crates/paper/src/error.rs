//! The error every fallible paper call returns, by cause.
//!
//! Display reproduces the message the trader, the log or the control plane
//! reads, so a caller that shows it needs no translation.

use std::fmt;

/// Why a paper call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaperError {
    /// A typed value breaks the rule of its field; carries the rule's wording.
    Invalid(String),
    /// A document (catalogue, rates, state, rules file) does not read.
    Unreadable(String),
    /// The current state forbids the call (nothing to restore, locked).
    Refused(String),
    /// A file system call failed; the message is the operating system's.
    Io(String),
}

impl PaperError {
    /// A value that breaks the rule of its field.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// A document that does not read.
    pub fn unreadable(reason: impl fmt::Display) -> Self {
        Self::Unreadable(reason.to_string())
    }

    /// A call the current state forbids.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused(reason.into())
    }

    /// A file system failure.
    pub fn io(source: impl fmt::Display) -> Self {
        Self::Io(source.to_string())
    }

    /// The message, without the cause.
    pub fn message(&self) -> &str {
        match self {
            Self::Invalid(text) | Self::Unreadable(text) | Self::Refused(text) | Self::Io(text) => {
                text
            }
        }
    }
}

impl fmt::Display for PaperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for PaperError {}
