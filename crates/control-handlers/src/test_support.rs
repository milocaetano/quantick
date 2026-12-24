//! A fake window and a fake access: every port a family names, over plain
//! fields a test sets and reads back. The second implementation of each port,
//! after the application's own adapter.
//! Test-only: built for this crate's tests, and for another crate's through the
//! `test-support` feature, enabled from a dev-dependency only.
#![cfg_attr(not(test), allow(dead_code))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "test fakes: a failed expectation panics like `assert!`"
)]

use quantick_engine::{Side, Trade};
use quantick_sources::history_reach::{HistoryReach, ReachProgress};
use quantick_sources::history_run::RunStatus;
use quantick_stores::config::AppConfig;
use rust_decimal::Decimal;

/// A test window's `TabDirectory` over the tab ids it names, in screen order,
/// with the first on screen.
#[cfg(test)]
macro_rules! fake_tab_directory {
    ($host:ty, |$this:ident| $ids:expr) => {
        impl $crate::TabDirectory for $host {
            fn active_tab_index(&self) -> usize {
                0
            }
            fn tab_position(&self, tab_id: u64) -> Option<usize> {
                let $this = self;
                $ids.iter().position(|id| *id == tab_id)
            }
            fn tab_id_at(&self, index: usize) -> u64 {
                let $this = self;
                $ids[index]
            }
        }
    };
}
#[cfg(test)]
pub(crate) use fake_tab_directory;

mod access;
mod chart;
mod desk;
mod indicators;
mod pane;
#[cfg(test)]
mod paper;
mod tab;
mod window;

#[cfg(test)]
pub(crate) use access::FakeAccess;
pub(crate) use indicators::FakeIndicators;
#[cfg(test)]
pub(crate) use indicators::rebuilt;
pub use pane::FakePane;
#[cfg(test)]
pub(crate) use pane::{FakeBubbles, FakeDoor, FakeTape, FlowPane, lane_starts};
#[cfg(test)]
pub(crate) use paper::{DeskWindow, NoDesk, PaperDesk};
pub use tab::FakeTab;
pub use window::FakeWindow;
#[cfg(test)]
pub(crate) use window::TabsWindow;

/// The main-click default a fake window opens with.
pub(crate) const FAKE_DEFAULT_REACH: HistoryReach = HistoryReach::Sessions(9);

/// One fake feed: its id, the symbols it offers and the contract each of
/// those rolls onto.
pub(crate) type FakeFeed<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);

/// One call `C`, run on `host` as the registry runs its docked handler.
#[cfg(test)]
pub(crate) fn run_call<C: crate::call::Call<H>, H: ?Sized>(
    host: &mut H,
    access: &mut FakeAccess,
    actor: &quantick_control::envelope::ActorContext,
    input: &serde_json::Value,
) -> Result<serde_json::Value, quantick_control::error::ControlError> {
    crate::call::handler::<C, H, FakeAccess>()(host, access, actor, input)
}

/// [`run_call`] as the fake assistant, over an access nobody reads afterwards.
#[cfg(test)]
pub(crate) fn call_as_assistant<C: crate::call::Call<H>, H: ?Sized>(
    host: &mut H,
    input: &serde_json::Value,
) -> Result<serde_json::Value, quantick_control::error::ControlError> {
    let actor = FakeWindow::assistant();
    run_call::<C, H>(host, &mut FakeAccess::default(), &actor, input)
}

/// A config over `feeds`.
pub(crate) fn fake_config(feeds: &[FakeFeed<'_>]) -> AppConfig {
    let feeds: Vec<serde_json::Value> = feeds
        .iter()
        .map(|(id, symbols, rolls)| {
            let rolls: std::collections::BTreeMap<_, _> = rolls.iter().copied().collect();
            serde_json::json!({
                "id": id,
                "name": id,
                "provider": "binance",
                "symbols": symbols,
                "contract_rolls": rolls,
            })
        })
        .collect();
    let config =
        serde_json::json!({ "default_feed": "fake", "default_symbol": "FAKE", "feeds": feeds });
    serde_json::from_value(config).expect("a valid config")
}

/// The fixed time a fake access tells a handler it runs at.
pub(crate) const FAKE_NOW_UNIX_MS: i64 = 100;

/// A run paging toward `reach`, nothing pulled yet.
pub(crate) fn loading(reach: HistoryReach) -> RunStatus {
    RunStatus::Loading(ReachProgress {
        reach,
        oldest_ms: 0,
        sessions_reached: 0,
        traded_ms: 0,
        prints_pulled: 0,
        pages: 0,
    })
}

/// A buy print at `price`, the `id`th second of the epoch.
pub(crate) fn trade(id: u64, price: i64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: i64::try_from(id).expect("small id") * 1_000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}
