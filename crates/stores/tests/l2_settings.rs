//! The L2 tab's settings are the asset's: what the trader changes there is
//! filed and comes back when the app opens again.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use quantick_orderflow::{DisplayGrouping, HeatmapConfig, IntensityMode};
use quantick_stores::bubble_asset_store::{AssetBinding, AssetBubblesStore};
use quantick_stores::bubble_assets::{self, ASSETS_FILE, L2Settings};
use quantick_stores::bubble_look::BubbleLook;
use quantick_stores::bubble_presets::{self, PresetSource};
use quantick_stores::config::AppConfig;
use rust_decimal::Decimal;

mod scratch {
    quantick_test_support::scratch!();
}

/// One view opened on `symbol` from the assets file at `path`, as the app opens it.
fn open(path: &Path, symbol: &str) -> (BubbleLook, HeatmapConfig) {
    let app: AppConfig =
        toml::from_str(include_str!("../../ui-egui/config/feeds.toml")).expect("shipped feeds");
    let store = AssetBubblesStore::load(path.to_owned()).shared();
    let mut config = HeatmapConfig::default();
    let presets = bubble_presets::embedded();
    let (binding, settings) = AssetBinding::bind(store, &app, ("binance", symbol), &presets, false);
    let mut look = BubbleLook::open((presets, PresetSource::Embedded, None), &mut config);
    look.bind(binding);
    look.wear(&settings, false, &mut config);
    (look, config)
}

/// A hand change of `symbol`'s settings, filed and written to disk.
fn change(path: &Path, symbol: &str, edit: impl FnOnce(&mut HeatmapConfig)) {
    let (mut look, mut config) = open(path, symbol);
    let before = config.clone();
    edit(&mut config);
    look.note_config_change(&before, &config);
    let _ = look.sync(&config, false, false);
    let store = look.asset().expect("bound").store().clone();
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
}

/// Every setting of the L2 tab away from its default.
fn tune(config: &mut HeatmapConfig) {
    config.show_liquidity = false;
    config.show_buy_aggressions = false;
    config.show_sell_aggressions = false;
    config.show_aligned_depletion = false;
    config.show_unattributed_reductions = false;
    config.min_unattributed_reduction = 0.75;
    config.min_unattributed_pull_share = 0.125;
    config.liquidity_correlation_ms = 400;
    config.display_grouping = DisplayGrouping::Multiple(5);
    config.opacity = 0.4;
    config.gamma = 0.5;
    config.intensity_mode = IntensityMode::Fixed(Decimal::from(250));
    config.retention_ms = 60 * 60_000;
    // As the panel's apply button writes the bucket.
    config.price_grouping = Decimal::from(10);
    config.chosen_price_grouping = Some(Decimal::from(10));
}

fn l2_of(config: &HeatmapConfig) -> String {
    format!(
        "{:?}",
        (
            (
                config.show_liquidity,
                config.show_buy_aggressions,
                config.show_sell_aggressions,
                config.show_aligned_depletion,
                config.show_unattributed_reductions,
                config.min_unattributed_reduction,
                config.min_unattributed_pull_share,
            ),
            (
                config.liquidity_correlation_ms,
                config.display_grouping,
                config.opacity,
                config.gamma,
                &config.intensity_mode,
                config.retention_ms,
                config.price_grouping,
                config.chosen_price_grouping,
            ),
        )
    )
}

#[test]
fn the_l2_tabs_settings_come_back_for_their_asset_alone() {
    let dir = scratch::ScratchDir::new("l2-restart");
    let path = dir.join(ASSETS_FILE);
    let declared = l2_of(&open(&path, "ETHUSDT").1);
    change(&path, "BTCUSDT", tune);

    let mut tuned = HeatmapConfig::default();
    tune(&mut tuned);
    assert_eq!(l2_of(&open(&path, "BTCUSDT").1), l2_of(&tuned));
    assert_eq!(l2_of(&open(&path, "ETHUSDT").1), declared);
}

fn worn(l2: &str) -> HeatmapConfig {
    let dir = scratch::ScratchDir::new("l2-file");
    let path = dir.join(ASSETS_FILE);
    change(&path, "BTCUSDT", |config| config.show_liquidity = false);
    let text = std::fs::read_to_string(&path).expect("the store");
    let edited = text.replace("show_liquidity = false", l2);
    assert_ne!(edited, text);
    bubble_assets::validate(&edited).expect("the file still opens");
    std::fs::write(&path, edited).expect("the store");
    open(&path, "BTCUSDT").1
}

#[test]
fn a_value_unknown_or_out_of_range_falls_back_and_the_file_opens() {
    let default = l2_of(&HeatmapConfig::default());
    for bad in [
        "show_liquidity = 7",
        "min_unattributed_reduction = 1.5",
        "min_unattributed_pull_share = nan",
        "liquidity_correlation_ms = -1",
        "opacity = 3.0",
        "gamma = 0.0",
        "retention_ms = 999999999999",
        "retention_ms = 1",
        "chosen_price_grouping = \"0\"",
        "chosen_price_grouping = \"2000000\"",
        "display_grouping = \"hexagonal\"",
        "display_grouping = { multiple = 0 }",
        "intensity_mode = { fixed = \"-4\" }",
        "a_setting_of_a_newer_build = true",
    ] {
        assert_eq!(l2_of(&worn(bad)), default, "{bad}");
    }
    let mixed = worn("opacity = 3.0\ngamma = 0.5");
    assert_eq!((mixed.opacity, mixed.gamma), (0.9, 0.5), "the rest is kept");
}

/// A file written before this table, and an entry whose L2 tab nobody touched.
#[test]
fn an_untouched_l2_tab_writes_nothing_and_an_old_file_opens_on_defaults() {
    let dir = scratch::ScratchDir::new("l2-old");
    let path = dir.join(ASSETS_FILE);
    change(&path, "BTCUSDT", |config| config.bubbles.max_radius = 29.0);
    let text = std::fs::read_to_string(&path).expect("the store");
    assert!(!text.contains(".l2]"), "{text}");
    let (look, config) = open(&path, "BTCUSDT");
    assert_eq!(config.bubbles.max_radius, 29.0);
    assert_eq!(l2_of(&config), l2_of(&HeatmapConfig::default()));
    assert_eq!(
        look.settings(&config, false, false).l2,
        L2Settings::default()
    );

    change(&path, "BTCUSDT", |config| config.gamma = 0.5);
    let text = std::fs::read_to_string(&path).expect("the store");
    let table = text.split(".l2]").nth(1).expect("the table");
    assert_eq!(table.trim(), "gamma = 0.5", "only what differs");
}

#[test]
fn the_l2_reset_is_filed_and_the_chosen_bucket_stays_as_on_screen() {
    let dir = scratch::ScratchDir::new("l2-reset");
    let path = dir.join(ASSETS_FILE);
    change(&path, "BTCUSDT", tune);
    change(&path, "BTCUSDT", HeatmapConfig::reset_l2_visuals);
    let (_, config) = open(&path, "BTCUSDT");
    let kept = HeatmapConfig {
        price_grouping: Decimal::from(10),
        chosen_price_grouping: Some(Decimal::from(10)),
        ..HeatmapConfig::default()
    };
    assert_eq!(l2_of(&config), l2_of(&kept));
}

/// Wearing a saved bucket over a recording book would clear it.
#[test]
fn a_saved_bucket_waits_while_the_book_records() {
    let mut saved = HeatmapConfig::default();
    tune(&mut saved);
    let mut recording = HeatmapConfig {
        enabled: true,
        ..HeatmapConfig::default()
    };
    L2Settings::of(&saved).wear(&mut recording);
    assert_eq!(
        recording.price_grouping,
        HeatmapConfig::default().price_grouping
    );
    assert_eq!(recording.chosen_price_grouping, Some(Decimal::from(10)));
}
