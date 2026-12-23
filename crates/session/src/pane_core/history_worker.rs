//! The pane's history publication on the host's threads; the recut thread
//! is `quantick_chart::history_publication`'s.
use quantick_chart::history_publication::{HistoryPublication, RecutThread};
#[cfg(any(test, feature = "test-support"))]
use {quantick_backpressure::worker::WorkerThreads, quantick_chart::state::ChartState};

#[cfg(not(any(test, feature = "test-support")))]
pub type HistoryWorker<T> = HistoryPublication<RecutThread<T>>;

/// Hold the real worker's publication at a deterministic test boundary.
#[cfg(any(test, feature = "test-support"))]
pub struct HistoryWorker<T: WorkerThreads> {
    publication: HistoryPublication<RecutThread<T>>,
    pub held: bool,
    /// Reads as a failed rebuild until a retry, keeping every page.
    pub fail: bool,
}
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> Default for HistoryWorker<T> {
    fn default() -> Self {
        Self {
            publication: HistoryPublication::default(),
            held: false,
            fail: false,
        }
    }
}
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> HistoryWorker<T> {
    pub fn poll(&mut self, state: &ChartState) -> bool {
        self.fail || (self.publication.poll(state) && !self.held)
    }
    pub fn recut_failed(&self) -> bool {
        self.publication.recut_failed() || (self.fail && self.publication.recut_pending().is_some())
    }
    pub fn cancel_recut(&mut self) {
        if self.publication.recut_pending().is_some() {
            self.fail = false;
        }
        self.publication.cancel_recut();
    }
    pub fn take_recut(&mut self, state: &ChartState) -> Option<ChartState> {
        if self.held {
            return None;
        }
        self.publication.take_recut(state)
    }
    pub fn pending(&self) -> bool {
        !self.fail && self.publication.pending()
    }
    pub fn failed(&self) -> bool {
        self.fail || self.publication.failed()
    }
    pub fn retry(&mut self) -> bool {
        std::mem::take(&mut self.fail) | self.publication.retry()
    }
}
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> std::ops::Deref for HistoryWorker<T> {
    type Target = HistoryPublication<RecutThread<T>>;
    fn deref(&self) -> &Self::Target {
        &self.publication
    }
}
#[cfg(any(test, feature = "test-support"))]
impl<T: WorkerThreads> std::ops::DerefMut for HistoryWorker<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.publication
    }
}
