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
use std::fmt;

/// What a window that lends no palette answers to every market call.
pub(crate) const UNAVAILABLE: &str = "markets cannot be opened here";

/// Why a market call refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketError {
    /// The window lends no palette: markets cannot be opened here.
    Unavailable,
    /// The tab being switched closed since the palette opened.
    TabGone,
    /// The active tab is a recording, which has no market to switch.
    RecordedSession,
    /// The bar text does not parse, or the tab cannot cut it on arrival.
    BadBar { bar: String, reason: String },
    /// The tab the palette row showed closed.
    TabShowingClosed { symbol: String },
    /// The tab moved on to another symbol since the palette opened.
    TabMoved { from_symbol: String },
    /// The switch to `to` did not land: the tab is gone.
    SwitchFailed { to: String },
    /// The tab's source owner refused the switch to `to`.
    SwitchRefused {
        to: String,
        refusal: SourceSwitchRefusal,
    },
    /// The notice's contract is no longer the one the feed reports unlisted.
    NoUnlistedContract,
    /// The roll the notice offered is no longer on offer.
    RollNotOnOffer { target: String },
    /// The roll's own rule refused.
    Roll(RollRefusal),
    /// The workspace picked would drop edits, and the palette puts no question.
    KeepsEdits(String),
    /// An add-and-switch failed and its take-back was refused: the market
    /// stays listed, said so rather than silently.
    StaysListed {
        cause: Box<MarketError>,
        symbol: String,
        refusal: String,
    },
    /// An owner outside this crate refused, in its own words.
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

impl fmt::Display for MarketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str(UNAVAILABLE),
            Self::TabGone => f.write_str("The tab being switched has closed"),
            Self::RecordedSession => f.write_str("A recorded session has no market to switch"),
            Self::BadBar { bar, reason } => write!(f, "Bars {bar}: {reason}"),
            Self::TabShowingClosed { symbol } => {
                write!(f, "The tab showing {symbol} has closed")
            }
            Self::TabMoved { from_symbol } => {
                write!(f, "The tab no longer shows {from_symbol}")
            }
            Self::SwitchFailed { to } => write!(f, "Could not switch to {to}"),
            Self::SwitchRefused { to, refusal } => {
                write!(f, "Could not switch to {to}: {}", refusal.reason())
            }
            Self::NoUnlistedContract => {
                f.write_str("The feed no longer reports an unlisted contract")
            }
            Self::RollNotOnOffer { target } => {
                write!(f, "{target} is no longer the roll on offer")
            }
            Self::Roll(refusal) => f.write_str(refusal.reason()),
            Self::KeepsEdits(sentence) => f.write_str(sentence),
            Self::StaysListed {
                cause,
                symbol,
                refusal,
            } => write!(f, "{cause}; {symbol} stays listed: {refusal}"),
            Self::Owner(fault) => fault.fmt(f),
        }
    }
}

impl std::error::Error for MarketError {}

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
mod tests {
    use super::*;

    #[test]
    fn each_sentence_reads_as_the_toast_it_replaced() {
        assert_eq!(
            MarketError::Unavailable.to_string(),
            "markets cannot be opened here"
        );
        assert_eq!(
            MarketError::SwitchFailed {
                to: "WINZ26".into()
            }
            .to_string(),
            "Could not switch to WINZ26"
        );
        assert_eq!(
            MarketError::RollNotOnOffer {
                target: "WINZ26".into()
            }
            .to_string(),
            "WINZ26 is no longer the roll on offer"
        );
        assert_eq!(
            MarketError::BadBar {
                bar: "x".into(),
                reason: "nope".into()
            }
            .to_string(),
            "Bars x: nope"
        );
    }

    #[test]
    fn a_refused_take_back_names_the_market_that_stays_listed() {
        let error = MarketError::StaysListed {
            cause: Box::new(MarketError::SwitchFailed { to: "SOL".into() }),
            symbol: "SOL".into(),
            refusal: "a tab shows it".into(),
        };
        assert_eq!(
            error.to_string(),
            "Could not switch to SOL; SOL stays listed: a tab shows it"
        );
    }
}
