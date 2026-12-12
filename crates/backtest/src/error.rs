//! The error the backtest harness's fallible calls return, by cause.
//!
//! Display reproduces the message the operator reads on stderr or in the
//! `BACKTEST_*` events, so a caller that shows it needs no translation.

use std::fmt;

/// Why a backtest call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BacktestError {
    /// `--help` was asked: not a failure, the usage text is the answer.
    HelpRequested,
    /// The flags as given are refused; carries the rule's wording.
    Usage(String),
    /// The run itself could not proceed (missing folder, unreadable or
    /// uncompilable input, unwritable output).
    Run(String),
}

impl BacktestError {
    /// Flags that are refused.
    pub fn usage(reason: impl Into<String>) -> Self {
        Self::Usage(reason.into())
    }

    /// A run that cannot proceed.
    pub fn run(reason: impl Into<String>) -> Self {
        Self::Run(reason.into())
    }
}

/// A bare message from flag parsing is a usage refusal.
impl From<String> for BacktestError {
    fn from(reason: String) -> Self {
        Self::Usage(reason)
    }
}

impl fmt::Display for BacktestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HelpRequested => f.write_str("help"),
            Self::Usage(text) | Self::Run(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for BacktestError {}
