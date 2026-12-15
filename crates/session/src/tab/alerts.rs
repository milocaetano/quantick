//! The alert observer port, and the feed link's lifecycle as facts
//! ([`crate::pane_alerts`] is the port).
use crate::pane_alerts::{Facts, Observer};
use crate::pane_stack::StackPane;
use crate::tab_shell::TabShell;
use quantick_stores::alerts::Source;

/// The pane's facts, its marks scoped by its layout.
pub fn facts<P: StackPane>(pane: &P) -> Facts<'_> {
    let core = pane.core();
    crate::pane_alerts::facts(core, core.layout.drawings_key.as_ref())
}

/// The feed projection: the link's connection and replay state, as facts.
pub fn observe_alert_lifecycle<S: TabShell>(tab: &super::Tab<S>, observer: &mut dyn Observer) {
    observer.source(Source {
        feed: &tab.core.active.0,
        symbol: &tab.core.active.1,
        generation: tab.link.feed_generation(),
        connected: tab.link.feed_connection
            == quantick_sources::feed_event::FeedConnectionState::Connected,
        hydrating: tab
            .loading
            .is_active(quantick_chart::loading::LoadingTask::History),
        replay: (tab.link.replay.as_ref())
            .map(|replay| (replay.session.path.as_path(), replay.status.playing)),
    });
    for (pane, _) in tab.panes() {
        observer.pane(facts(pane), None);
    }
}
