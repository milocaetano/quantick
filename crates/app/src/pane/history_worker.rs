//! The pane's history publication on this window's threads; the recut
//! thread is `quantick_chart::history_publication`'s.
use crate::worker_progress::OsThreads;
use quantick_chart::history_publication::{HistoryPublication, RecutThread};
#[cfg(test)]
use quantick_chart::state::ChartState;

#[cfg(not(test))]
pub(super) type HistoryWorker = HistoryPublication<RecutThread<OsThreads>>;

/// Hold the real worker's publication at a deterministic UI test boundary.
#[cfg(test)]
#[derive(Default)]
pub(super) struct HistoryWorker {
    publication: HistoryPublication<RecutThread<OsThreads>>,
    pub held: bool,
    /// Reads as a failed rebuild until a retry, keeping every page.
    pub fail: bool,
}
#[cfg(test)]
impl HistoryWorker {
    pub fn poll(&mut self, state: &ChartState) -> bool {
        self.fail || (self.publication.poll(state) && !self.held)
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
#[cfg(test)]
impl std::ops::Deref for HistoryWorker {
    type Target = HistoryPublication<RecutThread<OsThreads>>;
    fn deref(&self) -> &Self::Target {
        &self.publication
    }
}
#[cfg(test)]
impl std::ops::DerefMut for HistoryWorker {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.publication
    }
}
