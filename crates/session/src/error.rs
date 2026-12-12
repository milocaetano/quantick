//! The error every fallible session call returns, by cause.
//!
//! Display reproduces the sentence the trader, the log or the control plane
//! reads, so a caller that shows it needs no translation.

use std::fmt;

use quantick_paper::PaperError;

/// Why a session call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// A wire input states no command; carries the sentence a caller corrects.
    Input(String),
    /// A strategy or script cannot be armed; carries why.
    Arm(String),
    /// The region of the chart the strategy rides refuses it.
    Region(String),
    /// The strategy desk's fixed refusal: no such instance, still watching.
    Desk(&'static str),
    /// The paper account or its desk refuses.
    Paper(PaperError),
}

impl SessionError {
    /// A wire input that states no command.
    pub fn input(reason: impl Into<String>) -> Self {
        Self::Input(reason.into())
    }

    /// A strategy or script that cannot be armed.
    pub fn arm(reason: impl Into<String>) -> Self {
        Self::Arm(reason.into())
    }

    /// A chart region that refuses the strategy.
    pub fn region(reason: impl Into<String>) -> Self {
        Self::Region(reason.into())
    }
}

/// The strategy desk words its refusals as fixed sentences.
impl From<&'static str> for SessionError {
    fn from(sentence: &'static str) -> Self {
        Self::Desk(sentence)
    }
}

impl From<PaperError> for SessionError {
    fn from(error: PaperError) -> Self {
        Self::Paper(error)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(text) | Self::Arm(text) | Self::Region(text) => f.write_str(text),
            Self::Desk(text) => f.write_str(text),
            Self::Paper(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Paper(error) => Some(error),
            _ => None,
        }
    }
}
