//! The one error every fallible guard step returns, by cause.
//!
//! Display reproduces the message a developer or CI reads, so a caller that prints it needs no
//! translation.

use std::fmt;

/// Why a guard step could not finish.
#[derive(Debug)]
pub enum GuardError {
    /// A file could not be read: `<subject> is unreadable: <message>`.
    Unreadable {
        /// The path that could not be read.
        subject: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A position in some input and what is wrong there: `<at>: <reason>`.
    Located {
        /// A `path:line` or `line N` position.
        at: String,
        /// What is wrong at that position.
        reason: String,
    },
    /// An inner error under the scope it surfaced in: `<scope>: <source>`.
    Scoped {
        /// The path or stage the inner error belongs to.
        scope: String,
        /// The inner failure.
        source: Box<GuardError>,
    },
    /// The input breaks a rule of the guard; carries the rule's wording.
    Invalid(String),
}

impl GuardError {
    /// `subject` could not be read.
    pub fn unreadable(subject: impl fmt::Display, source: std::io::Error) -> Self {
        Self::Unreadable {
            subject: subject.to_string(),
            source,
        }
    }

    /// `reason` at the position `at`.
    pub fn located(at: impl fmt::Display, reason: impl fmt::Display) -> Self {
        Self::Located {
            at: at.to_string(),
            reason: reason.to_string(),
        }
    }

    /// `reason` at source line `line` (one-based).
    pub fn at_line(line: usize, reason: impl fmt::Display) -> Self {
        Self::located(format!("line {line}"), reason)
    }

    /// `source` surfaced in `scope`.
    pub fn scoped(scope: impl fmt::Display, source: GuardError) -> Self {
        Self::Scoped {
            scope: scope.to_string(),
            source: Box::new(source),
        }
    }

    /// A rule of the guard the input breaks.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { subject, source } => write!(f, "{subject} is unreadable: {source}"),
            Self::Located { at, reason } => write!(f, "{at}: {reason}"),
            Self::Scoped { scope, source } => write!(f, "{scope}: {source}"),
            Self::Invalid(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for GuardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable { source, .. } => Some(source),
            Self::Scoped { source, .. } => Some(source.as_ref()),
            Self::Located { .. } | Self::Invalid(_) => None,
        }
    }
}

/// A measurement that could not be taken, and why. A sum over a walk that
/// skipped something is smaller than the tree, which is the flattering
/// direction, so the walk returns this instead of a smaller number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasured {
    /// One `"  <path>: <reason>"` line per path or directory the walk could
    /// not measure, in the order the walk met them.
    pub missed: Vec<String>,
}

impl std::error::Error for Unmeasured {}

impl fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} path(s) could not be measured:\n{}",
            self.missed.len(),
            self.missed.join("\n")
        )
    }
}
