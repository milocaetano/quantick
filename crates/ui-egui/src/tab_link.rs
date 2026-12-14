//! The shell side of a tab's feed: the tab's one door to the feed host and its
//! runtimes. The tab's typed requests go through [`FeedLink::request`].

use std::path::PathBuf;

pub(crate) use quantick_feed::plugin::spawn_registered as spawn_plugin;
pub(crate) use quantick_feed::{DepthEvent, FeedHandle, FeedLink, ReplayRequest, spawn_live};
use quantick_session::sources::config::{MetaTraderSettings, ProviderKind};
use quantick_session::tab_core::drain::DepthPull;
use tokio::sync::mpsc::error::TryRecvError;

/// A live feed spawner: [`spawn_live`], or the one a test injects.
pub(crate) type LiveFeedSpawn<'a> =
    dyn FnMut(ProviderKind, &str, &MetaTraderSettings, Option<PathBuf>) -> FeedHandle + 'a;

/// The next depth event on `link`'s book channel, if one waits.
pub(crate) fn next_depth(link: &mut FeedLink) -> DepthPull<DepthEvent> {
    match link.book_events.try_recv() {
        Ok(event) => DepthPull::Event(event),
        Err(TryRecvError::Empty) => DepthPull::Empty,
        Err(TryRecvError::Disconnected) => DepthPull::Closed,
    }
}

/// Spawn a feed that plays `recording`.
pub(crate) fn spawn_recording(recording: ReplayRequest, mt: &MetaTraderSettings) -> FeedHandle {
    let source = quantick_feed::FeedSource::Replay(Box::new(recording));
    quantick_feed::spawn(source, mt, crate::paper_home::shelf_dir())
}

/// A Binance-capable handle on `events` whose other channels are closed, for
/// a tab test that needs a feed and nothing it says.
#[cfg(test)]
pub(crate) fn test_handle(
    events: tokio::sync::mpsc::Receiver<quantick_feed::FeedEvent>,
) -> FeedHandle {
    use tokio::sync::mpsc;
    let (_book, book_events) = mpsc::channel(8);
    let (commands, _) = mpsc::channel(8);
    FeedHandle {
        events,
        book_events,
        notices: quantick_feed::silent_notices(),
        capabilities: quantick_feed::fixed_capabilities(ProviderKind::Binance.capabilities()),
        latency: quantick_feed::unsplit_latency(),
        commands,
        replay: None,
    }
}
