//! The one error every fallible store call returns, by cause.
//!
//! Display reproduces the message the trader or the control plane reads, so a
//! caller that shows it needs no translation.

use std::fmt;

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A file system call failed; the message is the operating system's.
    #[error("{0}")]
    Io(#[source] std::io::Error),
    /// A file system call failed while doing `context`.
    #[error("{context}: {source}")]
    IoContext {
        /// What was attempted, e.g. `cannot read <path>`.
        context: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A document did not parse or serialize; carries the parser's reason.
    #[error("{0}")]
    Parse(String),
    /// The input breaks a rule of the store; carries the rule's wording.
    #[error("{0}")]
    Invalid(String),
    /// The named item does not exist.
    #[error("{0}")]
    NotFound(String),
    /// A migration step cannot carry what an older document held.
    #[error("{0}")]
    Migration(String),
    /// The store refuses the write.
    #[error("{0}")]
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

impl From<quantick_sources::plugin::ProtocolError> for StoreError {
    fn from(error: quantick_sources::plugin::ProtocolError) -> Self {
        Self::Invalid(error.to_string())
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

/// Log a store's failed write and hand the result back, so a caller that only
/// needs the log may drop it.
pub(crate) fn report_unsaved(
    written: Result<(), StoreError>,
    path: &std::path::Path,
    event_code: &'static str,
    action: &'static str,
) -> Result<(), StoreError> {
    if let Err(error) = &written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code,
            path = %path.display(),
            %error,
            action,
            "a store file was not saved"
        );
    }
    written
}
