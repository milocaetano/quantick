//! What the tab strip and the feed snapshot say of a feed that ended.

use quantick_sources::feed_event::FeedConnectionState;
use quantick_workspace::arrangement::strip::TabFeed;

use super::*;
use crate::control_hosting::feed;
use crate::tab_chips::chips_of;

/// Wiring only: `quantick_session::feed_state` decides when a feed has ended.
#[test]
fn an_ended_feed_is_lost_on_its_chip_and_in_the_snapshot() {
    let mut desk = Desk::new();
    let theme = quantick_appearance::ResolvedTheme::default();
    let config = test_config();
    desk.runtime.tabs.runtime_mut(0).link.feed_connection = FeedConnectionState::Connected;
    for (closed, chip, word) in [
        (false, TabFeed::Live, "connected"),
        (true, TabFeed::Disconnected, "ended"),
    ] {
        let tab = desk.runtime.tabs.runtime_mut(0);
        tab.port.events_closed = closed;
        tab.drain_feed(0);
        let chips = chips_of((&desk.runtime, &config), &[0], &theme);
        assert_eq!(chips[0].feed, chip, "closed: {closed}");
        let snapshot = feed::snapshot(&desk.runtime.tabs, &config, None);
        assert_eq!(snapshot.tabs[0].connection_state, word, "closed: {closed}");
    }
}
