//! A retained chart and a pending recut, independent of the caller's scheduler.

use super::state::{BarConfiguration, ChartState, HistoryRebuild};
use quantick_engine::Trade;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Small tapes can be recut in the caller; longer tapes need a runner.
pub const HISTORY_WORKER_TRADES: usize = 50_000;
/// Maximum live tail folded during one publication poll.
const LIVE_CATCHUP_TRADES: usize = 4096;
const MAX_WORKER_FAILURES: u8 = 2;

mod recut_thread;
pub use recut_thread::RecutThread;

/// The scheduling boundary. The runner owns threads and result delivery.
pub trait HistoryRunner: Default {
    fn start(&mut self, rebuild: HistoryRebuild, cancelled: Arc<AtomicBool>) -> bool;
    fn finished(&mut self) -> Result<Option<ChartState>, HistoryRunnerStopped>;
    fn retire(&mut self, state: ChartState);
}

#[derive(Debug)]
pub struct HistoryRunnerStopped;

struct Active {
    series_revision: u64,
    source_len: usize,
    pages: Vec<Arc<Vec<Trade>>>,
    /// The bar rule asked for, when this is a switch of it and not a page.
    spec: Option<BarConfiguration>,
    cancelled: Arc<AtomicBool>,
    result: Option<ChartState>,
    caught_up: usize,
    ready: bool,
    samples: usize,
    last_sample: Option<quantick_engine::DealSample>,
}

#[derive(Default)]
pub struct HistoryPublication<R: HistoryRunner> {
    runner: R,
    active: Option<Active>,
    queued: Vec<Arc<Vec<Trade>>>,
    /// The bar rule the trader asked for and the display does not show yet.
    /// It goes before the pages, which are then cut by it.
    recut: Option<BarConfiguration>,
    failures: u8,
    failed: bool,
    /// While set, pages queue and no recut starts: a history run in flight
    /// keeps the visible bars still and publishes once, when it ends.
    held: bool,
}

impl<R: HistoryRunner> HistoryPublication<R> {
    /// Whether older pages are still to be shown.
    pub fn pending(&self) -> bool {
        let paging = (self.active.as_ref()).is_some_and(|active| active.spec.is_none());
        !self.failed && (paging || !self.queued.is_empty())
    }

    /// Cut the displayed tape by `spec`, to be taken with [`Self::take_recut`].
    /// Asking again for the same rule changes nothing.
    pub fn recut_to(&mut self, spec: BarConfiguration) {
        if self.recut != Some(spec) {
            self.recut = Some(spec);
            self.failed = false;
            self.abandon();
        }
    }

    /// The bar rule asked for and not taken yet.
    pub fn recut_pending(&self) -> Option<BarConfiguration> {
        self.recut
    }

    /// Forget the bar rule asked for; the pages it held back go on.
    pub fn cancel_recut(&mut self) {
        if self.recut.take().is_some() {
            self.abandon();
            self.failed = false;
            self.failures = 0;
        }
    }

    /// Stop the recut under way; its pages are queued again, oldest request first.
    fn abandon(&mut self) {
        if let Some(mut active) = self.active.take() {
            active.cancelled.store(true, Ordering::Relaxed);
            if let Some(result) = active.result {
                self.runner.retire(result);
            }
            active.pages.append(&mut self.queued);
            self.queued = active.pages;
            // A late result must not enter the next recut's channel.
            self.runner = R::default();
        }
    }

    pub fn enqueue(&mut self, trades: Arc<Vec<Trade>>) {
        self.failed = false;
        if !trades.is_empty() {
            self.queued.push(trades);
        }
    }

    /// Hold or release publication. Releasing starts one recut of every page
    /// queued while held.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// Every page accepted and not yet on the display, in arrival order: the
    /// pages a recut is working on, then those queued behind it, so a pane built
    /// from the displayed tape publishes the same tape its siblings will.
    pub fn unpublished_pages(&self) -> Vec<Arc<Vec<Trade>>> {
        self.active
            .iter()
            .flat_map(|active| active.pages.iter())
            .chain(&self.queued)
            .cloned()
            .collect()
    }

    pub fn cancel(&mut self) {
        self.abandon();
        self.queued.clear();
        self.recut = None;
        self.failures = 0;
        self.failed = false;
        // Each source gets its own result channel; late results cannot enter it.
        self.runner = R::default();
    }

    fn start(&mut self, displayed: &ChartState) {
        if self.failed || self.active.is_some() {
            return;
        }
        let (pages, snapshot) = if let Some(spec) = self.recut {
            (
                Vec::new(),
                displayed.history_rebuild(Vec::new()).cut_by(spec),
            )
        } else if self.held || self.queued.is_empty() {
            return;
        } else {
            let pages = std::mem::take(&mut self.queued);
            (pages.clone(), displayed.history_rebuild(pages))
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        if !self.runner.start(snapshot, Arc::clone(&cancelled)) {
            self.queued.extend(pages);
            self.runner = R::default();
            self.record_failure();
            return;
        }
        self.active = Some(Active {
            series_revision: displayed.series_revision(),
            source_len: displayed.trades().len(),
            pages,
            spec: self.recut,
            cancelled,
            result: None,
            caught_up: displayed.trades().len(),
            ready: false,
            samples: displayed.deal_samples().len(),
            last_sample: displayed.deal_samples().last().copied(),
        });
    }

    /// Only a complete recut with an ordered live tail can replace the display.
    pub fn poll(&mut self, displayed: &ChartState) -> bool {
        if self.failed {
            return true;
        }
        self.start(displayed);
        let Some(active) = self.active.as_mut() else {
            return self.queued.is_empty();
        };
        let readings_changed = active.samples > displayed.deal_samples().len()
            || (active.samples > 0
                && displayed.deal_samples().get(active.samples - 1).copied() != active.last_sample)
            || displayed
                .deal_samples()
                .get(active.samples)
                .is_some_and(|sample| {
                    displayed
                        .trades()
                        .get(active.source_len.saturating_sub(1))
                        .is_some_and(|trade| sample.time_ms <= trade.timestamp_ms)
                });
        if active.series_revision != displayed.series_revision() || readings_changed {
            self.abandon();
            self.start(displayed);
            return false;
        }
        if active.result.is_none() {
            match self.runner.finished() {
                Ok(Some(result)) => active.result = Some(result),
                Ok(None) => return false,
                Err(HistoryRunnerStopped) => {
                    self.abandon();
                    self.record_failure();
                    return false;
                }
            }
        }
        if active.spec.is_none() && !self.queued.is_empty() {
            let active = recut(self.active.take());
            if let Some(result) = active.result {
                self.runner.retire(result);
            }
            let mut pages = active.pages;
            pages.append(&mut self.queued);
            self.queued = pages;
            self.start(displayed);
            return false;
        }
        active.ready = false;
        let candidate = recut(active.result.as_mut());
        // Samples may arrive while the worker runs. Readings are ingested
        // before their tail, as on the ordinary chart path, builder included.
        for sample in &displayed.deal_samples()[active.samples..] {
            candidate.observe_deals(*sample);
        }
        active.samples = displayed.deal_samples().len();
        active.last_sample = displayed.deal_samples().last().copied();
        let end = (active.caught_up + LIVE_CATCHUP_TRADES).min(displayed.trades().len());
        for trade in displayed.trades().range(active.caught_up..end) {
            candidate.ingest_live(trade);
        }
        active.caught_up = end;
        if end != displayed.trades().len() {
            return false;
        }
        debug_assert!(active.source_len <= end);
        active.ready = true;
        active.spec.is_none() || self.queued.is_empty()
    }

    /// Take a ready result only when every pane in the caller's publication is ready.
    pub fn take_ready(&mut self, displayed: &ChartState) -> Option<ChartState> {
        let ready = |active: &Active| active.ready && active.spec.is_none();
        if !self.queued.is_empty() || !self.active.as_ref().is_some_and(ready) {
            return None;
        }
        self.take_result(displayed)
    }

    /// Take the switched bar rule's chart, once it holds every live print.
    /// Panes switch on their own, so this waits for no other pane.
    pub fn take_recut(&mut self, displayed: &ChartState) -> Option<ChartState> {
        let ready = |active: &Active| active.ready && active.spec.is_some();
        if !self.active.as_ref().is_some_and(ready) {
            return None;
        }
        self.recut = None;
        self.take_result(displayed)
    }

    fn take_result(&mut self, displayed: &ChartState) -> Option<ChartState> {
        let mut result = self.active.take()?.result?;
        result.advance_history_revision(displayed);
        self.failures = 0;
        Some(result)
    }

    pub fn retire(&mut self, state: ChartState) {
        self.runner.retire(state);
    }

    fn record_failure(&mut self) {
        self.failures += 1;
        self.failed = self.failures >= MAX_WORKER_FAILURES;
    }

    /// Whether the pages cannot be shown until [`Self::retry`].
    pub fn failed(&self) -> bool {
        self.failed && self.recut.is_none()
    }

    /// Whether the worker gave the bar rule up: the caller cuts it itself.
    pub fn recut_failed(&self) -> bool {
        self.failed && self.recut.is_some()
    }

    /// Retry retained pages without fetching or losing them.
    pub fn retry(&mut self) -> bool {
        if !self.failed() {
            return false;
        }
        self.failed = false;
        self.failures = 0;
        true
    }
}

/// The recut state a step of the publication has just checked is present.
#[allow(
    clippy::expect_used,
    reason = "every step reads `active` or its result only after the check above it found them; absence is a state-machine bug, not data"
)]
fn recut<T>(found: Option<T>) -> T {
    found.expect("the recut is active and completed at this step")
}

#[cfg(test)]
#[path = "history_publication_tests.rs"]
mod tests;

impl<R: HistoryRunner> Drop for HistoryPublication<R> {
    fn drop(&mut self) {
        self.cancel();
    }
}
