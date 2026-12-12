//! Why a market cannot be opened as asked.
//!
//! Display reproduces the sentence the trader and the control plane read.

use std::fmt;

/// Why [`MarketSnapshot::choice`](super::MarketSnapshot::choice) refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenChoiceError {
    /// The config's market list does not hold the market.
    NotListed { symbol: String, feed_id: String },
    /// No workspace carries the name.
    NoSuchWorkspace { name: String },
}

impl fmt::Display for OpenChoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotListed { symbol, feed_id } => {
                write!(f, "{symbol} is not in the {feed_id} list")
            }
            Self::NoSuchWorkspace { name } => write!(f, "No workspace is named {name}"),
        }
    }
}

impl std::error::Error for OpenChoiceError {}
