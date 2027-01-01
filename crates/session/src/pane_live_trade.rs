//! One live print folded across a tab's pane stack: the effect owners
//! [`TabMarket::execute_live_trade`] walks in its fixed stage order.
//!
//! Contract: the host lends its paper as a [`PrintPaper`], its panes as a
//! [`PaneStackMut`], its alert observer and the print's alarm tagger, and
//! names where each pane's drawings key lives. Which pane hears the print,
//! in what order, and what the alerts and strategies see of it is decided
//! here; the host keeps the clock, the transport and the stage plan.
//!
//! [`TabMarket::execute_live_trade`]: crate::market::TabMarket::execute_live_trade

use std::borrow::BorrowMut;

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::state::dec_from_f64;
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use quantick_engine::Trade;
use quantick_paper::PaperAccount;
use quantick_stores::alerts::Observation;
use quantick_stores::script_alarms::Tagger;
use quantick_strategy::DisarmReason;
use quantick_strategy::runner::StrategyPort;
use quantick_workspace::canvas::presets::MAX_CANVAS_PANES;
use quantick_workspace::market_settings::DrawingKey;
use smallvec::SmallVec;

use crate::live_trade::{LiveTradeOwners, PaneFold};
use crate::pane_alerts;
use crate::pane_core::{PaneCore, PaneFlow};
use crate::pane_stack::{PaneStackMut, StackPane};
use crate::paper::TabPaper;
use crate::strategies::{Evaluation, LiveClose, Print, TabStrategies};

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
    /// Tags each ring with this print's market and its pane's bars.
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
        pane.ingest_live_trade_observed(trade, &mut |_, bar, poc, slot| {
            fold.close(bar, poc, slot);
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
    ) -> Evaluation {
        // A strategy's order is asked about with this print's bars.
        let state = &self.stack.flow.core().series.state;
        self.paper.tab_paper().tell_locks_print(state);
        let panes = self.stack.read().panes().map(|(pane, _)| pane.core());
        let mut answer = evaluate(self.paper.tab_paper(), strategies, panes, now_ms);
        for (id, ring) in &mut answer.rings {
            let pane = (self.stack.read().panes()).find(|(pane, _)| pane.core().id == *id);
            if let Some((pane, _)) = pane {
                ring.tag = self.alarms.tag(*pane.core().series.state.spec());
            }
        }
        answer
    }
}

/// Resolve the drawing an instance is anchored to into the kernel's
/// terms, for the bar that closed at `slot`: the price band between the
/// rectangle's anchors, and whether that slot falls inside its span of
/// the tape. `None` when the drawing is gone, marks another market, or
/// lost its footing on this series — a region that cannot honestly be
/// tested holds fire.
///
/// The one name both the closed-bar and the forming-bar paths resolve by.
#[must_use]
pub fn drawing_region(
    drawings: &Drawings<DrawingTool>,
    id: DrawingId,
    slot: usize,
) -> Option<(quantick_strategy::Region, bool)> {
    let (a, b, active) = quantick_drawings::alert_geometry::region_at(drawings, id, slot)?;
    Some((
        quantick_strategy::Region::new(dec_from_f64(a)?, dec_from_f64(b)?),
        active,
    ))
}

/// Evaluate `panes` against the print the paper account has already consumed.
/// The flow pane comes first, then the context stack: a strategy armed on the
/// second stacked chart has to trade and ring like one armed on the first.
/// The supplied clock only governs alarms; commands still acknowledge immediately.
fn evaluate<'p, A, T, F>(
    paper: &mut TabPaper<A>,
    strategies: &mut TabStrategies<DrawingId>,
    panes: impl IntoIterator<Item = &'p PaneCore<T, F>>,
    now_ms: u64,
) -> Evaluation
where
    A: BorrowMut<PaperAccount>,
    T: WorkerThreads + 'p,
    F: PaneFlow + 'p,
{
    let events = paper.account_mut().borrow_mut().drain_bot_events();
    let panes: SmallVec<[&PaneCore<T, F>; MAX_CANVAS_PANES]> = panes.into_iter().collect();
    let ids: SmallVec<[u64; MAX_CANVAS_PANES]> = panes.iter().map(|pane| pane.id).collect();
    let pane = |id: u64| panes.iter().copied().find(|pane| pane.id == id);
    // Bars a switch is replacing give no signal, not even to a strategy armed
    // since it was asked for.
    for pane in panes.iter().filter(|pane| pane.recut_pending().is_some()) {
        let Some(armed) = strategies.existing_mut(pane.id) else {
            continue;
        };
        for command in armed.disarm_all(DisarmReason::BarSpecChanged) {
            let _ = paper.apply(command);
        }
    }
    let answer = strategies.evaluate(
        &ids,
        paper,
        Print {
            events: &events,
            now_ms,
        },
        |id, drawing| pane(id).is_some_and(|pane| pane.drawings.index_of(drawing).is_some()),
        |id, drawing, slot| pane(id).and_then(|pane| drawing_region(&pane.drawings, drawing, slot)),
        |id| pane(id)?.series.forming(),
    );
    (paper.account_mut().borrow_mut()).set_bot_listening(answer.watching > 0);
    answer
}

#[cfg(test)]
#[path = "pane_live_trade_tests.rs"]
mod tests;
