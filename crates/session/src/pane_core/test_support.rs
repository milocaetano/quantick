//! A pane on the test host's threads, for the tests of this crate and of a
//! crate that drives a pane (`test-support`); nothing shipping builds it.

use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_chart::state::{BarConfiguration, BarSpec};

use super::{Drawings, PaneCore};

/// A pane on the test host's threads, hearing no order flow.
pub type ChartPane = PaneCore<TestThreads, ()>;

impl ChartPane {
    /// The flow pane on `spec`; the symbol names no book here.
    pub fn flow(id: u64, spec: impl Into<BarConfiguration>, _symbol: String) -> Self {
        Self::new(id, spec.into(), Some(()), indicators(), Drawings::default())
    }

    /// The time pane: time bars of `interval_ms`.
    pub fn time(id: u64, interval_ms: i64) -> Self {
        let spec = BarSpec::Time(interval_ms.max(1)).into();
        Self::new(id, spec, None, indicators(), Drawings::default())
    }
}

/// The indicator worker on the test host, titles passed through verbatim.
fn indicators() -> IndicatorWorker {
    IndicatorWorker::start::<TestThreads>(monotonic(), INDICATOR_EVENT_QUEUE, str::to_owned)
}
