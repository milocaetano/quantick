//! An order-flow pane on the test host's threads and the embedded presets,
//! for the tests of this crate and of a crate that drives the pane
//! (`test-support`); nothing shipping builds it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_backpressure::progress::WorkerProgress;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::BookWorker;
use quantick_stores::bubble_presets::{BubblePreset, PresetSource, embedded};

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

/// A pane on `BTCUSDT`.
#[must_use]
pub fn pane() -> OrderflowPane<TestThreads> {
    pane_on("BTCUSDT")
}
