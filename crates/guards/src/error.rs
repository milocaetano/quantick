//! The one error every fallible guard step returns, by cause.
//!
//! Display reproduces the message a developer or CI reads, so a caller that
//! prints it needs no translation. The crate has no dependencies, so this is a
//! plain enum rather than a derive.

use std::fmt;

/// Why a guard step could not finish.
#[derive(Debug)]
pub enum GuardError {
    /// A file system call failed: `<subject>: <operating system message>`.
    Io {
        /// The path, or the thing being done to it.
        subject: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A file could not be read: `<subject> is unreadable: <message>`.
    Unreadable {
        /// The path that could not be read.
        subject: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A file in a walk could not be read: `<subject>: could not be read: <message>`.
    CouldNotRead {
        /// The path, as a walk's report line indents it.
        subject: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A file could not be written: `<subject> is unwritable: <message>`.
    Unwritable {
        /// The path that could not be written.
        subject: String,
        /// The operating system's failure.
        source: std::io::Error,
    },
    /// A program could not be started: `<program> could not be run: <message>`.
    Unrunnable {
        /// The program that was to run.
        program: String,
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
    /// A measurement refused because the walk skipped paths: `<guard>: <detail>`.
    Unmeasured {
        /// The guard that was measuring.
        guard: String,
        /// The report lines naming every path the walk missed.
        detail: String,
    },
    /// The input breaks a rule of the guard; carries the rule's wording.
    Invalid(String),
}

impl GuardError {
    /// A file system failure on `subject`.
    pub fn io(subject: impl fmt::Display, source: std::io::Error) -> Self {
        Self::Io {
            subject: subject.to_string(),
            source,
        }
    }

    /// `subject` could not be read.
    pub fn unreadable(subject: impl fmt::Display, source: std::io::Error) -> Self {
        Self::Unreadable {
            subject: subject.to_string(),
            source,
        }
    }

    /// `subject` could not be read during a walk.
    pub fn could_not_read(subject: impl fmt::Display, source: std::io::Error) -> Self {
        Self::CouldNotRead {
            subject: subject.to_string(),
            source,
        }
    }

    /// `subject` could not be written.
    pub fn unwritable(subject: impl fmt::Display, source: std::io::Error) -> Self {
        Self::Unwritable {
            subject: subject.to_string(),
            source,
        }
    }

    /// `program` could not be started.
    pub fn unrunnable(program: impl fmt::Display, source: std::io::Error) -> Self {
        Self::Unrunnable {
            program: program.to_string(),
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

    /// `guard` could not measure: the walk missed what `unmeasured` names.
    pub fn unmeasured(guard: impl fmt::Display, unmeasured: impl fmt::Display) -> Self {
        Self::Unmeasured {
            guard: guard.to_string(),
            detail: unmeasured.to_string(),
        }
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
            Self::Io { subject, source } => write!(f, "{subject}: {source}"),
            Self::Unreadable { subject, source } => write!(f, "{subject} is unreadable: {source}"),
            Self::CouldNotRead { subject, source } => {
                write!(f, "{subject}: could not be read: {source}")
            }
            Self::Unwritable { subject, source } => write!(f, "{subject} is unwritable: {source}"),
            Self::Unrunnable { program, source } => {
                write!(f, "{program} could not be run: {source}")
            }
            Self::Located { at, reason } => write!(f, "{at}: {reason}"),
            Self::Scoped { scope, source } => write!(f, "{scope}: {source}"),
            Self::Unmeasured { guard, detail } => write!(f, "{guard}: {detail}"),
            Self::Invalid(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for GuardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. }
            | Self::Unreadable { source, .. }
            | Self::Unwritable { source, .. }
            | Self::CouldNotRead { source, .. }
            | Self::Unrunnable { source, .. } => Some(source),
            Self::Scoped { source, .. } => Some(source.as_ref()),
            Self::Located { .. } | Self::Unmeasured { .. } | Self::Invalid(_) => None,
        }
    }
}
