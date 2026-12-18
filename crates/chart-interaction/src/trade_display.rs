//! Which closed trades a chart pane paints, chosen per pane from its canvas
//! menu's "Show trades" rows.
//!
//! Contract: a pane keeps one [`TradeDisplay`]; its five values persist as
//! pane settings under the `TRADES_*` ids (`quantick_stores::pane_setting`), so
//! a workspace saves and reopens them and the wire sets a source with
//! `set_pane_switch`. The scope is [`TradeScope`], set as one choice
//! (`MenuIntent::SetTradeScope`) because it moves two switches together.
//! Owner: this crate, beside the menu that offers the rows; the paint that
//! obeys them is `quantick_session::trade_scene`.

/// How far back a pane paints closed trades.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TradeScope {
    /// This session's trades and every journaled one of the pane's market.
    All,
    /// Only the trades this session closed.
    Session,
    /// No trade marks at all.
    None,
}

/// Switch id: the pane paints trades at all.
pub const TRADES_SHOWN: &str = "trades_shown";
/// Switch id: journaled trades from earlier sessions paint beside this session's.
pub const TRADES_JOURNALED: &str = "trades_journaled";
/// Switch id: trades closed on a live feed paint.
pub const TRADES_LIVE: &str = "trades_live";
/// Switch id: trades closed on a replay (the simulator over a recording) paint.
pub const TRADES_REPLAY: &str = "trades_replay";
/// Switch id: trades a broker executed paint.
pub const TRADES_BROKER: &str = "trades_broker";

/// One pane's trade paint choice. A selected ledger row paints whatever this
/// says; everything else paints only when both its scope and its source are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Five independent persisted switches.
pub struct TradeDisplay {
    pub shown: bool,
    pub journaled: bool,
    pub live: bool,
    pub replay: bool,
    pub broker: bool,
}

impl Default for TradeDisplay {
    /// Every trade of the market, live and replay; broker executions only
    /// when asked for.
    fn default() -> Self {
        Self {
            shown: true,
            journaled: true,
            live: true,
            replay: true,
            broker: false,
        }
    }
}

impl TradeDisplay {
    #[must_use]
    pub fn scope(self) -> TradeScope {
        match (self.shown, self.journaled) {
            (false, _) => TradeScope::None,
            (true, true) => TradeScope::All,
            (true, false) => TradeScope::Session,
        }
    }

    /// Answers whether the choice moved. `None` keeps whether journaled
    /// trades were wanted, so showing trades again returns to the last scope.
    pub fn set_scope(&mut self, scope: TradeScope) -> bool {
        let before = *self;
        self.shown = scope != TradeScope::None;
        if self.shown {
            self.journaled = scope == TradeScope::All;
        }
        before != *self
    }
}

#[cfg(test)]
#[path = "trade_display_tests.rs"]
mod tests;
