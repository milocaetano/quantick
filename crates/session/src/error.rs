//! The error every fallible session call returns, by cause.
//!
//! Display reproduces the sentence the trader, the log or the control plane
//! reads, so a caller that shows it needs no translation.

use quantick_paper::PaperError;

/// Why a session call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    /// A wire input states no command; carries the sentence a caller corrects.
    #[error("{0}")]
    Input(String),
    /// A strategy or script cannot be armed; carries why.
    #[error("{0}")]
    Arm(String),
    /// The region of the chart the strategy rides refuses it.
    #[error("{0}")]
    Region(String),
    /// The strategy desk's fixed refusal: no such instance, still watching.
    #[error("{0}")]
    Desk(&'static str),
    /// The paper account or its desk refuses.
    #[error("{0}")]
    Paper(#[from] PaperError),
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
