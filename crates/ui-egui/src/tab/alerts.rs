//! The alert observer port, and the feed link's lifecycle as facts
//! ([`quantick_session::pane_alerts`] is the port).
pub(crate) use quantick_session::pane_alerts::{Facts, Observer};
use quantick_session::pane_stack::StackPane;
use quantick_session::tab_shell::TabShell;
pub(crate) use quantick_stores::alerts::{Observation, Source};

/// The pane's facts, its marks scoped by its layout.
pub(crate) fn facts<P: StackPane>(pane: &P) -> Facts<'_> {
    let core = pane.core();
    quantick_session::pane_alerts::facts(core, core.layout.drawings_key.as_ref())
}

/// The feed projection: the link's connection and replay state, as facts.
pub(crate) fn observe_alert_lifecycle<S: TabShell>(
    tab: &super::Tab<S>,
    observer: &mut dyn Observer,
) {
    observer.source(Source {
        feed: &tab.core.active.0,
        symbol: &tab.core.active.1,
        generation: tab.link.feed_generation(),
        connected: tab.link.feed_connection
            == quantick_session::link::FeedConnectionState::Connected,
        hydrating: tab.loading.is_active(crate::loading::LoadingTask::History),
        replay: (tab.link.replay.as_ref())
            .map(|replay| (replay.session.path.as_path(), replay.status.playing)),
    });
    for (pane, _) in tab.panes() {
        observer.pane(facts(pane), None);
    }
}
