use super::*;
use crate::app::control_host::tests::fake::{FAKE_FEED_ID, FAKE_SYMBOL, FakeWindow};

#[test]
fn the_feed_projection_names_the_fake_tabs_market() {
    let snapshot = <super::super::registry::Lens as FeedLens<_>>::feed(&FakeWindow::new(), None);
    assert_eq!(snapshot.tabs.len(), 1);
    assert_eq!(snapshot.tabs[0].requested_feed_id, FAKE_FEED_ID);
    assert_eq!(snapshot.tabs[0].requested_symbol, FAKE_SYMBOL);
}
