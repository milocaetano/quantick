//! A pane on the test host's threads, for the tests of this crate and of a
//! crate that drives a pane (`test-support`); nothing shipping builds it.

use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_chart::state::BarConfiguration;
use quantick_engine::bar_registry::definitions::TIME;

use super::{Drawings, PaneCore};

/// A pane on the test host's threads, hearing no order flow.
pub type ChartPane = PaneCore<TestThreads, ()>;

impl ChartPane {
    /// The flow pane on `spec`; the symbol names no book here.
    pub fn flow(id: u64, spec: impl Into<BarConfiguration>, _symbol: String) -> Self {
        open(id, spec.into(), Some(()))
    }

    /// The time pane: time bars of `interval_ms`.
    pub fn time(id: u64, interval_ms: i64) -> Self {
        open(id, TIME.of(interval_ms.max(1)), None)
    }
}

/// A pane on `spec` with no marks and the default layer catalog, its
/// indicator worker on the test host, titles passed through verbatim.
fn open(id: u64, spec: BarConfiguration, flow: Option<()>) -> ChartPane {
    let worker = IndicatorWorker::start::<TestThreads>(
        monotonic(),
        INDICATOR_EVENT_QUEUE,
        str::to_owned,
        Some(&quantick_indicators::javascript::fake::FAKE_RUNTIME),
    );
    ChartPane::new(
        id,
        spec,
        flow,
        worker,
        Drawings::default(),
        Default::default(),
    )
}
