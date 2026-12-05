//! Borrowed alert observation docking: the port a print reaches the alert
//! cache through, and a pane's facts as the cache reads them. No queue,
//! history scan or rule decisions; the cache lives in `quantick_stores::alerts`.
use quantick_alerts::ResetReason;
use quantick_backpressure::worker::WorkerThreads;
use quantick_session::pane_core::{PaneCore, PaneFlow};
use quantick_stores::alerts::{Observation, PaneFacts, Source};
use quantick_workspace::market_settings::DrawingKey;

/// One pane's facts at the cache's boundary.
pub type Facts<'a> = PaneFacts<'a, quantick_drawings::alerts::Facts<'a>>;

/// Where observations land; the host's runtime, or nothing.
pub trait Observer {
    fn reset(&mut self, reason: ResetReason);
    fn source(&mut self, source: Source<'_>);
    /// `None` refreshes lifecycle availability without evaluating a price.
    fn pane(&mut self, facts: Facts<'_>, observation: Option<Observation<'_>>);
}

impl Observer for () {
    fn reset(&mut self, _: ResetReason) {}
    fn source(&mut self, _: Source<'_>) {}
    fn pane(&mut self, _: Facts<'_>, _: Option<Observation<'_>>) {}
}

/// `core`'s facts, its marks scoped by the layout's `key`.
pub fn facts<'a, T: WorkerThreads, F: PaneFlow>(
    core: &'a PaneCore<T, F>,
    key: Option<&'a DrawingKey>,
) -> Facts<'a> {
    PaneFacts {
        id: core.id,
        series: &core.series.state,
        drawing_revision: core.drawings.revision(),
        drawings: core.drawings.alert_facts(key),
        prefix_slots: core.seam_slot(),
        hydrating: core.history_pending(),
    }
}
