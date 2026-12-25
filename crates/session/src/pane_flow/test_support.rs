//! An order-flow pane on the test host's threads and the embedded presets,
//! for the tests of this crate and of a crate that drives the pane
//! (`test-support`); nothing shipping builds it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_backpressure::progress::WorkerProgress;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_engine::Trade;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::BookWorker;
use quantick_stores::bubble_presets::{BubblePreset, PresetSource, embedded};
use rust_decimal::Decimal;

use super::OrderflowPane;

/// A pane for `symbol` on a started book worker, wearing the embedded presets.
#[must_use]
pub fn pane_on(symbol: &str) -> OrderflowPane<TestThreads> {
    let worker = BookWorker::start::<TestThreads>(symbol, WorkerProgress::on::<TestThreads>());
    OrderflowPane::new(symbol, worker, (embedded(), PresetSource::Embedded, None))
}

/// The same wearing a look of print bubbles on the ordinary tape, no dots.
#[must_use]
pub fn print_pane_on(symbol: &str) -> OrderflowPane<TestThreads> {
    let mut pane = pane_on(symbol);
    assert!(pane.edit_config(wear_prints));
    pane
}

/// A look a trader could save himself: print bubbles on the ordinary tape, no
/// dots and no tape of its own.
#[must_use]
pub fn prints_look() -> BubblePreset {
    BubblePreset::capture("my prints", &HeatmapConfig::default())
}

/// Put [`prints_look`] on `config`, as a hand edit of its settings.
pub fn wear_prints(config: &mut HeatmapConfig) {
    prints_look().apply_to(config);
}

/// Leave `symbols` saved on [`prints_look`] in the assets file at `path`, as an
/// earlier session would. A file already there stays. Written past the store,
/// so a test that refuses every store write still opens on it.
pub fn file_prints_look(path: &std::path::Path, symbols: &[&str]) {
    use quantick_stores::bubble_assets::{AssetBubbles, AssetBubblesFile, render};
    if path.exists() {
        return;
    }
    let mut file = AssetBubblesFile::default();
    for symbol in symbols {
        let settings = AssetBubbles::declared(&prints_look(), false);
        file.assets.insert((*symbol).to_owned(), settings);
    }
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the test home");
    std::fs::write(path, render(&file).expect("the assets render")).expect("the assets file");
}

/// A drawn book on `pane` with a level each side of `print` from its time,
/// changing at `until_ms`.
pub fn open_book(pane: &mut OrderflowPane<TestThreads>, print: &Trade, until_ms: i64) {
    pane.edit_config(|config| config.show_depth = true);
    pane.set_enabled(true, 1);
    let level = |ticks: i64, quantity: i64| {
        let price = print.price + Decimal::from(ticks);
        BookLevel::new(price, Decimal::from(quantity)).expect("a level")
    };
    let coverage = BookCoverage::Limited { levels_per_side: 1 };
    let snapshot = BookSnapshot::new(1, vec![level(-1, 5)], vec![level(1, 5)], coverage);
    let event = DepthEvent::Snapshot {
        symbol: pane.symbol.clone(),
        generation: 1,
        observed_at_ms: print.timestamp_ms,
        effective_at_ms: print.timestamp_ms,
        price_step: Some(Decimal::ONE),
        snapshot,
    };
    pane.handle_depth_event_at(event, print.timestamp_ms);
    let change = DepthEvent::Update {
        symbol: pane.symbol.clone(),
        generation: 1,
        event_time_ms: until_ms,
        delta: BookDelta::new(2, 2, vec![level(-1, 7)], vec![]),
    };
    pane.handle_depth_event_at(change, until_ms);
}

/// A pane on `BTCUSDT`.
#[must_use]
pub fn pane() -> OrderflowPane<TestThreads> {
    pane_on("BTCUSDT")
}
