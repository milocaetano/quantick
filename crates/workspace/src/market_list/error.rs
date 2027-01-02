//! Why a market cannot be opened as asked.
//!
//! Display reproduces the sentence the trader and the control plane read.

/// Why [`MarketSnapshot::choice`](super::MarketSnapshot::choice) refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenChoiceError {
    /// The config's market list does not hold the market.
    #[error("{symbol} is not in the {feed_id} list")]
    NotListed { symbol: String, feed_id: String },
    /// No workspace carries the name.
    #[error("No workspace is named {name}")]
    NoSuchWorkspace { name: String },
    /// The market's plugin is off or not installed.
    #[error("{why}")]
    Blocked { why: String },
}
