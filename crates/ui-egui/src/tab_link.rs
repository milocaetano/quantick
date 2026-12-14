//! The shell side of a tab's feed: the tab's one door to the feed host and its
//! runtimes. The tab pulls and asks through its [`FeedPort`]; the window reads
//! the port once a tick and tells the tab's state ([`reading`]).

use std::path::PathBuf;

use crate::config::{MetaTraderSettings, ProviderKind};
pub(crate) use quantick_feed::plugin::spawn_registered as spawn_plugin;
pub(crate) use quantick_feed::{DepthEvent, FeedHandle, FeedPort, ReplayRequest, spawn_live};
use quantick_session::feed_state::{FeedHooks, FeedReading};

/// A live feed spawner: [`spawn_live`], or the one a test injects.
pub(crate) type LiveFeedSpawn<'a> =
    dyn FnMut(ProviderKind, &str, &MetaTraderSettings, Option<PathBuf>) -> FeedHandle + 'a;

/// What the running feed behind `port` says now, as the tab's state is told it.
pub(crate) fn reading(port: &FeedPort) -> FeedReading {
    FeedReading {
        capabilities: port.capabilities(),
        latency: port.latency(),
        playback: port.playback(),
    }
}

/// The harness hooks a tab's feed state opens with; unset in a live session.
pub(crate) fn hooks() -> FeedHooks {
    FeedHooks {
        forced_stall: quantick_feed::stall::forced_from_env(),
        demo_gap_ms: quantick_feed::demo_gap_ms(),
        forced_latency: quantick_feed::forced_latency_split(),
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
