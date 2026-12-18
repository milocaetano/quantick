//! Feed, market-data capability, status, and provenance snapshot.

use crate::app::TabsPort;
use quantick_control_handlers::feed_source::{FeedLens, FeedSnapshot};
use quantick_shell_runtime::control_hosting::feed;

impl<P: TabsPort + ?Sized> FeedLens<P> for super::registry::Lens {
    fn feed(host: &P, now_ms: Option<i64>) -> FeedSnapshot {
        let reads = host.tab_reads();
        feed::snapshot(reads.tabs(), reads.config(), now_ms)
    }
}

/// The feed projection driven through the tabs family of a fake window.
#[cfg(test)]
#[path = "feed_tests.rs"]
mod port_tests;
