//! The window's alert observer, and the feed link's lifecycle as facts
//! ([`quantick_ui_model::pane_alerts`] is the port).
pub(crate) use quantick_stores::alerts::{Observation, Source};
pub(crate) use quantick_ui_model::pane_alerts::{Facts, Observer};

/// The pane's facts, its marks scoped by its layout.
pub(crate) fn facts(pane: &crate::pane::ChartPane) -> Facts<'_> {
    let key = pane.layout.drawings_key.as_ref();
    quantick_ui_model::pane_alerts::facts(&pane.core, key)
}

impl Observer for crate::app::alerts_runtime::Runtime {
    fn reset(&mut self, reason: quantick_alerts::ResetReason) {
        self.cache.reset(&mut self.core, reason);
    }
    fn source(&mut self, source: Source<'_>) {
        self.cache.source(source);
    }
    fn pane(&mut self, facts: Facts<'_>, observation: Option<Observation<'_>>) {
        self.cache.pane(
            &mut self.core,
            facts,
            observation,
            crate::metrics::wall_clock_ms,
            self.clock_origin.elapsed().as_millis() as u64,
        );
    }
}

/// The feed projection: the link's connection and replay state, as facts.
pub(crate) fn observe_alert_lifecycle(tab: &super::Tab, observer: &mut dyn Observer) {
    observer.source(Source {
        feed: &tab.core.active.0,
        symbol: &tab.core.active.1,
        generation: tab.link.feed_generation(),
        connected: tab.link.feed_connection == quantick_feed::FeedConnectionState::Connected,
        hydrating: tab.loading.is_active(crate::loading::LoadingTask::History),
        replay: (tab.link.replay.as_ref())
            .map(|replay| (replay.session.path.as_path(), replay.status.is_playing())),
    });
    for (pane, _) in tab.panes() {
        observer.pane(facts(pane), None);
    }
}
