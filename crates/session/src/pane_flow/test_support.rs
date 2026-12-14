//! An order-flow pane on the test host's threads and the embedded presets,
//! for the tests of this crate and of a crate that drives the pane
//! (`test-support`); nothing shipping builds it.
use quantick_backpressure::progress::WorkerProgress;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_orderflow::book_worker::BookWorker;
use quantick_stores::bubble_presets::{PresetSource, embedded};

use super::OrderflowPane;

/// A pane for `symbol` on a started book worker, wearing the embedded presets.
#[must_use]
pub fn pane_on(symbol: &str) -> OrderflowPane<TestThreads> {
    let worker = BookWorker::start::<TestThreads>(symbol, WorkerProgress::on::<TestThreads>());
    OrderflowPane::new(symbol, worker, (embedded(), PresetSource::Embedded, None))
}

/// A pane on `BTCUSDT`.
#[must_use]
pub fn pane() -> OrderflowPane<TestThreads> {
    pane_on("BTCUSDT")
}
