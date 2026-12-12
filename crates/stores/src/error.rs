//! The one error every fallible store call returns, by cause.
//!
//! Display reproduces the message the trader or the control plane reads, so a
//! caller that shows it needs no translation.

use std::fmt;

/// Why a store call failed.
#[derive(Debug)]
pub enum StoreError {
    /// A file system call failed; the message is the operating system's.
    Io(std::io::Error),
    /// A file system call failed while doing `context`.
    IoContext {
        /// What was attempted, e.g. `cannot read <path>`.
        context: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A document did not parse or serialize; carries the parser's reason.
    Parse(String),
    /// The input breaks a rule of the store; carries the rule's wording.
    Invalid(String),
    /// The named item does not exist.
    NotFound(String),
    /// A migration step cannot carry what an older document held.
    Migration(String),
    /// The store refuses the write.
    Refused(String),
}

impl StoreError {
    /// A rule of the store the input breaks.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// A document that does not parse or serialize.
    pub fn parse(reason: impl fmt::Display) -> Self {
        Self::Parse(reason.to_string())
    }

    /// An item that does not exist.
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound(what.into())
    }

    /// A file system failure while doing `context`.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::IoContext {
            context: context.into(),
            source,
        }
    }
}

impl From<quantick_sources::error::SourceError> for StoreError {
    fn from(error: quantick_sources::error::SourceError) -> Self {
        Self::Invalid(error.to_string())
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(source) => source.fmt(f),
            Self::IoContext { context, source } => write!(f, "{context}: {source}"),
            Self::Parse(text)
            | Self::Invalid(text)
            | Self::NotFound(text)
            | Self::Migration(text)
            | Self::Refused(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(source) | Self::IoContext { source, .. } => Some(source),
            Self::Parse(_)
            | Self::Invalid(_)
            | Self::NotFound(_)
            | Self::Migration(_)
            | Self::Refused(_) => None,
        }
    }
}

impl PartialEq for StoreError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Io(a), Self::Io(b)) => a.kind() == b.kind() && a.to_string() == b.to_string(),
            (
                Self::IoContext {
                    context: ca,
                    source: a,
                },
                Self::IoContext {
                    context: cb,
                    source: b,
                },
            ) => ca == cb && a.kind() == b.kind() && a.to_string() == b.to_string(),
            (Self::Parse(a), Self::Parse(b))
            | (Self::Invalid(a), Self::Invalid(b))
            | (Self::NotFound(a), Self::NotFound(b))
            | (Self::Migration(a), Self::Migration(b))
            | (Self::Refused(a), Self::Refused(b)) => a == b,
            _ => false,
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(source: std::io::Error) -> Self {
        Self::Io(source)
    }
}

impl From<quantick_workspace::write_refusal::WritesRefused> for StoreError {
    fn from(refused: quantick_workspace::write_refusal::WritesRefused) -> Self {
        Self::Refused(refused.to_string())
    }
}
