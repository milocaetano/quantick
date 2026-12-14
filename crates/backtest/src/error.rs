//! The error the backtest harness's fallible calls return, by cause.
//!
//! Display reproduces the message the operator reads on stderr or in the
//! `BACKTEST_*` events, so a caller that shows it needs no translation.

/// Why a backtest call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BacktestError {
    /// `--help` was asked: not a failure, the usage text is the answer.
    #[error("help")]
    HelpRequested,
    /// The flags as given are refused; carries the rule's wording.
    #[error("{0}")]
    Usage(String),
    /// The run itself could not proceed (missing folder, unreadable or
    /// uncompilable input, unwritable output).
    #[error("{0}")]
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
