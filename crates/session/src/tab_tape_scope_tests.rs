//! The WIN tape look is WIN's: every other market keeps, and gets back, its own.

use quantick_orderflow::LaneWindow;
use quantick_stores::bubble_presets::BubblePreset;
use quantick_stores::config::AppConfig;

use super::test_support::{TestTab, tab_on};

fn shipped_config() -> AppConfig {
    toml::from_str(include_str!("../../ui-egui/config/feeds.toml")).expect("shipped feeds parse")
}

fn appearance(tab: &TestTab) -> BubblePreset {
    let tape = tab.tape();
    BubblePreset::capture(tape.look().look_name(), tape.cached_config())
}

fn customize_crypto(tab: &mut TestTab) -> BubblePreset {
    let tape = tab.tape_mut();
    assert!(tape.edit_config(crate::pane_flow::test_support::wear_prints));
    tape.set_live_lane_window(LaneWindow::Fixed { ms: 17_000 });
    appearance(tab)
}

/// The tab's own symbol switch, without a live feed behind it.
fn select_market(tab: &mut TestTab, config: &AppConfig, feed: &str, symbol: &str) {
    tab.core.feed_id = feed.to_owned();
    tab.core.symbol = symbol.to_owned();
    tab.tape_mut().reset_for_symbol(symbol);
    tab.apply_asset_bubbles_after_switch(config);
}

#[test]
fn automatic_win_look_restores_the_prior_custom_crypto_appearance() {
    let mut config = shipped_config();
    let mut custom = config.feed("binance").unwrap().clone();
    custom.id = "custom-btc".to_owned();
    custom.bubble_preset = None;
    config.feeds.push(custom);
    for (feed, symbol) in [
        ("binance", "BTCUSDT"),
        ("binance", "ETHUSDT"),
        ("hyperliquid", "BTC"),
        ("custom-btc", "BTCUSDT"),
    ] {
        let mut tab = tab_on(&config, feed, symbol);
        let before = customize_crypto(&mut tab);
        select_market(&mut tab, &config, "metatrader-b3", "WINV26");
        assert!(tab.tape().cached_config().native_tape());
        select_market(&mut tab, &config, feed, symbol);
        assert_eq!(appearance(&tab), before, "restore the exact look on {feed}");
    }
}

#[test]
fn a_declared_look_stays_with_its_market() {
    let config = shipped_config();
    let mut tab = tab_on(&config, "binance", "BTCUSDT");
    let before = customize_crypto(&mut tab);
    select_market(&mut tab, &config, "metatrader-b3", "WINV26");
    select_market(&mut tab, &config, "metatrader-b3", "WDO$N");
    let declared = appearance(&tab);
    assert_eq!(declared.name, "mini index regions");
    assert_ne!(declared, before);
    select_market(&mut tab, &config, "binance", "BTCUSDT");
    assert_eq!(
        appearance(&tab),
        before,
        "BTC gets its own look back, not the mini dollar's"
    );
}

#[test]
fn a_tape_scope_ends_on_an_undeclared_symbol_inside_the_same_feed() {
    let mut config = shipped_config();
    config
        .feeds
        .iter_mut()
        .find(|f| f.id == "metatrader-b3")
        .unwrap()
        .bubble_preset = None;
    let mut tab = tab_on(&config, "metatrader-b3", "WDO$N");
    let before = customize_crypto(&mut tab);
    select_market(&mut tab, &config, "metatrader-b3", "WINV26");
    assert!(tab.tape().cached_config().native_tape());
    select_market(&mut tab, &config, "metatrader-b3", "WDO$N");
    assert_eq!(appearance(&tab), before);
}

#[test]
fn a_hop_inside_the_win_family_keeps_edits_and_btc_its_own_look() {
    let config = shipped_config();
    let mut tab = tab_on(&config, "binance", "BTCUSDT");
    let before = customize_crypto(&mut tab);
    select_market(&mut tab, &config, "metatrader-b3", "WIN$N");
    tab.tape_mut()
        .set_live_lane_window(LaneWindow::Fixed { ms: 7_000 });
    let edited_win = appearance(&tab);
    select_market(&mut tab, &config, "metatrader-b3", "WINV26");
    assert_eq!(appearance(&tab), edited_win, "one asset, one set of edits");
    select_market(&mut tab, &config, "binance", "BTCUSDT");
    assert_eq!(appearance(&tab), before, "BTC's own look");
}
