//! One simulated execution and why an exit happened: the facts a position
//! is built from and a venue reports. They sit below both `position` and
//! `events`, so neither has to import from the other in both directions.

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::order::OrderId;

/// Why an exit fill happened. Persisted in the trade history, so each
/// variant has a stable token (see [`ExitReason::as_str`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitReason {
    /// The protective stop was traded at or through.
    StopLoss,
    /// The protective limit was traded at or through.
    TakeProfit,
    /// The user closed or flattened at market.
    Manual,
    /// An opposite entry order netted against the position.
    Reversal,
    /// The session was reset (a replay seek rebuilds the past); the
    /// simulator flattens at the last mark rather than pretend continuity.
    Reset,
    /// The kill switch took the position off.
    KillSwitch,
}

impl ExitReason {
    /// Stable snake_case token used in the trade-history format.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StopLoss => "stop_loss",
            Self::TakeProfit => "take_profit",
            Self::Manual => "manual",
            Self::Reversal => "reversal",
            Self::Reset => "reset",
            Self::KillSwitch => "kill_switch",
        }
    }

    /// Inverse of [`as_str`](Self::as_str); `None` for an unknown token.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "stop_loss" => Some(Self::StopLoss),
            "take_profit" => Some(Self::TakeProfit),
            "manual" => Some(Self::Manual),
            "reversal" => Some(Self::Reversal),
            "reset" => Some(Self::Reset),
            "kill_switch" => Some(Self::KillSwitch),
            _ => None,
        }
    }
}

/// What a simulated execution was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRole {
    /// An entry order (market, limit or stop) met the market.
    Entry(OrderId),
    /// The position's protective stop fired.
    StopLoss,
    /// The position's protective limit fired.
    TakeProfit,
    /// A user-commanded market close.
    Close,
    /// A session reset flattened the position at the last mark. The only
    /// fill not proven by a print — labeled so the history never lies.
    Reset,
}

/// One simulated execution. `agg_id`/`timestamp_ms` are those of the print
/// that caused the fill — the audit trail back to the tape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub timestamp_ms: i64,
    pub agg_id: u64,
    /// Direction of this execution (not of the position).
    pub side: Side,
    pub price: Decimal,
    pub quantity: Decimal,
    pub role: FillRole,
}
