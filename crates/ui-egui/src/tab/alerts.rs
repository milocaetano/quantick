//! The alert observer port, and the feed link's lifecycle as facts
//! ([`quantick_ui_model::pane_alerts`] is the port).
pub(crate) use quantick_stores::alerts::{Observation, Source};
pub(crate) use quantick_ui_model::pane_alerts::{Facts, Observer};

/// The pane's facts, its marks scoped by its layout.
pub(crate) fn facts(pane: &crate::pane::ChartPane) -> Facts<'_> {
    let key = pane.layout.drawings_key.as_ref();
    quantick_ui_model::pane_alerts::facts(&pane.core, key)
}

/// The feed projection: the link's connection and replay state, as facts.
pub(crate) fn observe_alert_lifecycle(tab: &super::Tab, observer: &mut dyn Observer) {
    observer.source(Source {
        feed: &tab.core.active.0,
        symbol: &tab.core.active.1,
        generation: tab.link.feed_generation(),
        connected: tab.link.feed_connection
            == quantick_session::sources::feed_event::FeedConnectionState::Connected,
        hydrating: tab.loading.is_active(crate::loading::LoadingTask::History),
        replay: (tab.link.replay.as_ref())
            .map(|replay| (replay.session.path.as_path(), replay.status.is_playing())),
    });
    for (pane, _) in tab.panes() {
        observer.pane(facts(pane), None);
    }
}
