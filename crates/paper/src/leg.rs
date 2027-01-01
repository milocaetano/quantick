//! The two legs of a bracket: one enum for the account, the desk and the
//! strategy editor.

use quantick_engine::Side;
use quantick_trading::{Bracket, OrderRole};
use rust_decimal::Decimal;

/// Which of a bracket's two levels, whole or one rung's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    StopLoss,
    TakeProfit,
}

impl Leg {
    /// The two-letter word on the line's tag and on its handle.
    pub fn word(self) -> &'static str {
        match self {
            Self::StopLoss => "SL",
            Self::TakeProfit => "TP",
        }
    }

    /// The working-order role this leg rests as once it arms.
    #[must_use]
    pub fn role(self) -> OrderRole {
        match self {
            Self::StopLoss => OrderRole::StopLoss,
            Self::TakeProfit => OrderRole::TakeProfit,
        }
    }

    /// The *other* leg's level within a bracket — the one the R:R read is
    /// measured against while this one is being dragged.
    pub fn other(self, bracket: Bracket) -> Option<Decimal> {
        match self {
            Self::StopLoss => bracket.take_profit(),
            Self::TakeProfit => bracket.stop_loss(),
        }
    }

    pub fn level(self, bracket: Bracket) -> Option<Decimal> {
        match self {
            Self::StopLoss => bracket.stop_loss(),
            Self::TakeProfit => bracket.take_profit(),
        }
    }

    /// The bracket with this leg set to `level` (`None` clears it) and the
    /// other leg untouched; every amendment goes through here, so none drops the
    /// leg nobody was touching.
    pub fn applied(self, bracket: Bracket, level: Option<Decimal>) -> Bracket {
        match self {
            Self::StopLoss => Bracket::whole(level, bracket.take_profit()),
            Self::TakeProfit => Bracket::whole(bracket.stop_loss(), level),
        }
    }

    /// Whether this leg's price sits **above** the entry, for `side`.
    ///
    /// Geometry, not meaning: a short's stop is above its entry *and* on the losing
    /// side, so do not fold `decide_pending_leg`'s profit-side test into this.
    pub fn sits_above_entry(self, side: Side) -> bool {
        matches!(
            (self, side),
            (Self::TakeProfit, Side::Buy) | (Self::StopLoss, Side::Sell)
        )
    }
}
