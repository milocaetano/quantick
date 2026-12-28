//! A backfill reaches the pane's order flow as history, in one batch; a live print as live.

use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_engine::Trade;
use quantick_engine::bar_registry::definitions::TICK;
use rust_decimal::Decimal;

use super::print_at;
use crate::pane_core::{Drawings, PaneCore, PaneFlow};

/// What the pane told its order flow.
#[derive(Default)]
struct Heard {
    history_batches: Vec<usize>,
    live: usize,
}

impl PaneFlow for Heard {
    fn record_trade(&mut self, _: &Trade) {
        self.live += 1;
    }
    fn record_history(&mut self, trades: &[Trade]) {
        self.history_batches.push(trades.len());
    }
    fn observe_tape_price_grid(&mut self, _: Decimal, _: Option<Decimal>) {}
    fn reset_flow_executions(&mut self) {}
}

#[test]
fn a_backfill_reaches_the_order_flow_as_one_history_batch() {
    let worker = IndicatorWorker::start::<TestThreads>(
        monotonic(),
        INDICATOR_EVENT_QUEUE,
        str::to_owned,
        Some(&quantick_indicators::javascript::fake::FAKE_RUNTIME),
    );
    let mut pane = PaneCore::<TestThreads, Heard>::new(
        1,
        TICK.of(10),
        Some(Heard::default()),
        worker,
        Drawings::default(),
        Default::default(),
    );
    let backfill: Vec<_> = (0..30).map(print_at).collect();
    pane.ingest_backfill(&backfill);
    pane.ingest_live_trade(&print_at(30));

    let heard = pane.orderflow.as_ref().expect("a flow pane");
    assert_eq!(heard.history_batches, [30]);
    assert_eq!(heard.live, 1);
}
