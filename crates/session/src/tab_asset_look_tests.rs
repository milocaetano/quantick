//! The bubble look a tab wears follows its market: the feed's declared
//! preset when it opens or hops, and the trader's own pick otherwise.

use super::test_support::{tab_on, test_config};
use quantick_sources::config::ProviderKind;
use quantick_stores::bubble_presets::BubblePreset;
use quantick_stores::config::FeedConfig;

#[test]
fn each_symbol_of_a_feed_keeps_its_own_panel_look() {
    let mut config = test_config();
    config.feeds[0].bubble_preset = Some("live lane pie".to_string());
    config.feeds[0].symbols.push("OTHERUSDT".to_string());
    let mut tab = tab_on(&config, "binance", "TESTUSDT");
    assert_eq!(tab.tape().active_preset_for_test(), "live lane pie");
    assert!(
        tab.tape().config_for_test().bubble_candle_summary,
        "the pie preset folds closed bars into per-price summaries"
    );

    // The user picks a different look by hand on this symbol...
    assert!(tab.tape_mut().apply_preset("dense tape", false));
    // ...then hops to another symbol of the same feed, which is another
    // asset: it opens on the look the feed declares for it.
    tab.core.symbol = "OTHERUSDT".to_string();
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(tab.tape().active_preset_for_test(), "live lane pie");

    // Coming back brings the hand-picked look back with it.
    tab.core.symbol = "TESTUSDT".to_string();
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(tab.tape().active_preset_for_test(), "dense tape");
}

#[test]
fn switching_to_a_feed_with_a_declared_preset_applies_it_then() {
    // Feed "binance" declares nothing; a second feed declares the pie
    // look. Opening on the first must not apply it — moving to the
    // second must.
    let mut config = test_config();
    config.feeds.push(FeedConfig {
        bubble_preset: Some("live lane pie".to_string()),
        ..FeedConfig::new("mt", "MetaTrader 5", ProviderKind::MetaTrader, &["WINQ26"])
    });
    let mut tab = tab_on(&config, "binance", "TESTUSDT");
    let opened_with = tab.tape().active_preset_for_test().to_string();
    assert_ne!(
        opened_with, "live lane pie",
        "nothing declared, nothing applied"
    );

    // The switch path runs this after installing the new feed handle.
    tab.core.feed_id = "mt".to_string();
    tab.core.symbol = "WINQ26".to_string();
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(tab.tape().active_preset_for_test(), "live lane pie");
}

#[test]
fn a_symbol_hop_onto_a_symbol_declared_preset_applies_it() {
    // The feed declares the pie look; one of its symbols reads
    // differently and says so. Hopping onto that symbol applies its
    // look; hopping back applies the feed-wide one again, because the
    // resolved declarations differ in both directions.
    let mut config = test_config();
    config.feeds[0].bubble_preset = Some("live lane pie".to_string());
    config.feeds[0]
        .symbol_bubble_presets
        .insert("ETHUSDT".to_string(), "dense tape".to_string());
    let mut tab = tab_on(&config, "binance", "TESTUSDT");
    assert_eq!(tab.tape().active_preset_for_test(), "live lane pie");

    tab.core.symbol = "ETHUSDT".to_string();
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(tab.tape().active_preset_for_test(), "dense tape");

    tab.core.symbol = "TESTUSDT".to_string();
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(tab.tape().active_preset_for_test(), "live lane pie");
}

#[test]
fn an_undeclared_custom_feed_still_keeps_the_users_manual_tape_look() {
    let config = test_config();
    let mut tab = tab_on(&config, "binance", "TESTUSDT");
    assert!(tab.tape_mut().apply_preset("mini index regions", false));
    let appearance = |tab: &super::test_support::TestTab| {
        let tape = tab.tape();
        BubblePreset::capture(tape.active_preset_for_test(), tape.cached_config())
    };
    let before = appearance(&tab);
    tab.apply_asset_bubbles_after_switch(&config);
    assert_eq!(
        appearance(&tab),
        before,
        "a manual choice is the asset's own"
    );
}

#[test]
fn a_feed_declaring_an_unknown_bubble_preset_changes_nothing() {
    let mut config = test_config();
    config.feeds[0].bubble_preset = Some("no such preset".to_string());
    let with_unknown = tab_on(&config, "binance", "TESTUSDT");
    let untouched = tab_on(&test_config(), "binance", "TESTUSDT");
    assert_eq!(
        with_unknown.tape().active_preset_for_test(),
        untouched.tape().active_preset_for_test(),
        "a typo in the config must not restyle the chart"
    );
    assert_eq!(
        with_unknown.tape().config_for_test(),
        untouched.tape().config_for_test()
    );
}
