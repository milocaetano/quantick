//! One live print folded across a tab's pane stack: the effect owners
//! [`TabMarket::execute_live_trade`] walks in its fixed stage order.
//!
//! Contract: the host lends its paper as a [`PrintPaper`], its panes as a
//! [`PaneStackMut`], its alert observer and the print's alarm tagger, and
//! names where each pane's drawings key lives. Which pane hears the print,
//! in what order, and what the alerts and strategies see of it is decided
//! here; the host keeps the clock, the transport and the stage plan.
//!
//! [`TabMarket::execute_live_trade`]: quantick_session::market::TabMarket::execute_live_trade

use std::borrow::BorrowMut;

use quantick_drawings::DrawingId;
use quantick_engine::Trade;
use quantick_paper::PaperAccount;
use quantick_session::live_trade::{LiveTradeOwners, PaneFold};
use quantick_session::pane_stack::{PaneStackMut, StackPane};
use quantick_session::paper::TabPaper;
use quantick_session::strategies::{LiveClose, TabStrategies};
use quantick_stores::alerts::Observation;
use quantick_stores::script_alarms::Tagger;
use quantick_strategy::sound::Cue;
use quantick_workspace::market_settings::DrawingKey;

use crate::pane_alerts;

/// The paper a print reaches before any pane: the host's fill path, and the
/// tab's paper the strategies trade on.
pub trait PrintPaper {
    type Account: BorrowMut<PaperAccount>;
    /// The simulator fills against the print, with whatever the host does
    /// around a fill.
    fn on_print(&mut self, trade: &Trade);
    fn tab_paper(&mut self) -> &mut TabPaper<Self::Account>;
}

/// The actual effect owners for one print; no app or transport access, and of
/// the layout only each pane's drawings key.
pub struct StackPrint<'a, P, Pa> {
    pub paper: &'a mut Pa,
    pub stack: PaneStackMut<'a, P>,
    pub observer: &'a mut dyn pane_alerts::Observer,
    pub received_at_ms: i64,
    /// Tags each pane's closes with this print's market and that pane's bars.
    pub alarms: Tagger<'a>,
    /// Where pane `P` keeps the layout key its marks are scoped by.
    pub drawings_key: fn(&P) -> Option<&DrawingKey>,
}

impl<P: StackPane, Pa: PrintPaper> LiveTradeOwners for StackPrint<'_, P, Pa> {
    type Drawing = DrawingId;
    fn paper_trade(&mut self, trade: &Trade) {
        self.paper.on_print(trade);
    }
    fn pane_count(&self) -> usize {
        1 + self.stack.context.len()
    }
    fn fold_pane(&mut self, pane: usize, trade: &Trade) -> PaneFold {
        let pane = match pane.checked_sub(1) {
            None => &mut *self.stack.flow,
            Some(at) => &mut self.stack.context[at],
        };
        let pane = pane.core_mut();
        let mut fold = PaneFold::new(pane.id);
        let tag = self.alarms.tag(*pane.series.state.spec());
        pane.ingest_live_trade_observed(trade, tag, &mut |_, closed, slot| {
            fold.close(&closed.bar, closed.poc, slot);
        });
        fold
    }
    fn observe_alert(&mut self, pane: usize, trade: &Trade, close: Option<&LiveClose>) {
        let pane = pane
            .checked_sub(1)
            .map_or(&*self.stack.flow, |at| &self.stack.context[at]);
        let close = close.map(|close| (&close.bar, close.slot));
        let received_at_ms = self.received_at_ms;
        let observation = Observation {
            trade,
            received_at_ms,
            close,
        };
        let facts = pane_alerts::facts(pane.core(), (self.drawings_key)(pane));
        self.observer.pane(facts, Some(observation));
    }
    fn evaluate_strategies(
        &mut self,
        strategies: &mut TabStrategies<DrawingId>,
        now_ms: u64,
    ) -> Vec<Cue> {
        let panes = self.stack.read().panes().map(|(pane, _)| pane.core());
        crate::pane_strategies::evaluate(self.paper.tab_paper(), strategies, panes, now_ms)
    }
}

#[cfg(test)]
#[path = "pane_live_trade_tests.rs"]
mod tests;
