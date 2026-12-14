//! Why a market open, switch or roll refused, which the palette shows under
//! its field and a roll's toast says.
//!
//! One enum for the three flows that share their sentences: a switch that
//! rolls, a roll that switches, an open that parses a bar. `Display` is the
//! sentence the trader reads; a caller branches on the variant instead.

use super::RollRefusal;
use crate::feed_source::SourceSwitchRefusal;
use crate::owner_fault::OwnerFault;
use quantick_control::error::ControlError;
use quantick_stores::symbol_catalog::CatalogRefusal;
use thiserror::Error;

/// What a window that lends no palette answers to every market call.
pub(crate) const UNAVAILABLE: &str = "markets cannot be opened here";

/// Why a market call refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MarketError {
    /// The window lends no palette: markets cannot be opened here.
    #[error("{}", UNAVAILABLE)]
    Unavailable,
    /// The tab being switched closed since the palette opened.
    #[error("The tab being switched has closed")]
    TabGone,
    /// The active tab is a recording, which has no market to switch.
    #[error("A recorded session has no market to switch")]
    RecordedSession,
    /// The bar text does not parse, or the tab cannot cut it on arrival.
    #[error("Bars {bar}: {reason}")]
    BadBar { bar: String, reason: String },
    /// The tab the palette row showed closed.
    #[error("The tab showing {symbol} has closed")]
    TabShowingClosed { symbol: String },
    /// The tab moved on to another symbol since the palette opened.
    #[error("The tab no longer shows {from_symbol}")]
    TabMoved { from_symbol: String },
    /// The switch to `to` did not land: the tab is gone.
    #[error("Could not switch to {to}")]
    SwitchFailed { to: String },
    /// The tab's source owner refused the switch to `to`.
    #[error("Could not switch to {to}: {}", .refusal.reason())]
    SwitchRefused {
        to: String,
        refusal: SourceSwitchRefusal,
    },
    /// The notice's contract is no longer the one the feed reports unlisted.
    #[error("The feed no longer reports an unlisted contract")]
    NoUnlistedContract,
    /// The roll the notice offered is no longer on offer.
    #[error("{target} is no longer the roll on offer")]
    RollNotOnOffer { target: String },
    /// The roll's own rule refused.
    #[error("{}", .0.reason())]
    Roll(RollRefusal),
    /// The workspace picked would drop edits, and the palette puts no question.
    #[error("{0}")]
    KeepsEdits(String),
    /// An add-and-switch failed and its take-back was refused: the market
    /// stays listed, said so rather than silently.
    #[error("{cause}; {symbol} stays listed: {refusal}")]
    StaysListed {
        cause: Box<MarketError>,
        symbol: String,
        refusal: String,
    },
    /// An owner outside this crate refused, in its own words.
    #[error("{0}")]
    Owner(OwnerFault),
}

impl MarketError {
    /// A refusal an owner outside this crate wrote, verbatim.
    #[must_use]
    pub fn owner(sentence: impl Into<String>) -> Self {
        Self::Owner(OwnerFault::new(sentence))
    }

    /// Another call's refusal, carried with its message as the sentence.
    #[must_use]
    pub fn control(error: ControlError) -> Self {
        Self::owner(error.message)
    }
}

impl From<OwnerFault> for MarketError {
    fn from(fault: OwnerFault) -> Self {
        Self::Owner(fault)
    }
}

impl From<CatalogRefusal> for MarketError {
    fn from(refusal: CatalogRefusal) -> Self {
        Self::owner(refusal.to_string())
    }
}

impl From<RollRefusal> for MarketError {
    fn from(refusal: RollRefusal) -> Self {
        Self::Roll(refusal)
    }
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod error_tests;
