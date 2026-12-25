use super::*;
use crate::{bubble_asset_store::AssetBubblesStore, bubble_presets, config::AppConfig};
use quantick_orderflow::HeatmapConfig;

#[test]
fn tick_choices_refuse_assets_without_a_mode_and_unknown_names() {
    let mut config: AppConfig = crate::config::embedded();
    config
        .feeds
        .iter_mut()
        .find(|feed| feed.id == "hyperliquid")
        .unwrap()
        .symbols
        .push("BTCUSDT".to_owned());
    for (feed, symbol, allowed) in [
        ("binance", "BTCUSDT", true),
        ("binance-futures", "BTCUSDT.p", true),
        ("binance", "ETHUSDT", true),
        ("hyperliquid", "BTCUSDT", true),
        ("metatrader-tickmill", "XAUUSD", false),
        ("hyperliquid", "BTC", true),
        ("metatrader-b3", "WINV26", true),
        ("metatrader-b3", "WDO$N", false),
    ] {
        let presets = bubble_presets::embedded();
        let (binding, _) = crate::bubble_asset_store::AssetBinding::bind(
            AssetBubblesStore::default().shared(),
            &config,
            (feed, symbol),
            &presets,
            false,
        );
        let mut look = BubbleLook::open(
            (presets, bubble_presets::PresetSource::Embedded, None),
            &mut HeatmapConfig::default(),
        );
        look.bind(binding);
        assert_eq!(
            !look.tick_presets().is_empty(),
            allowed,
            "{symbol} on {feed}"
        );
        assert_eq!(look.asset_mode().is_some(), allowed);
        assert_eq!(look.tick_style(Some("Crypto default")).is_ok(), allowed);
        assert_eq!(
            look.tick_style(None),
            Ok(None),
            "review #29: dropping spheres is always allowed"
        );
        assert!(look.tick_style(Some("missing")).is_err());
    }
}

/// Review finding 7: a call that leaves the opacity out keeps what the pane
/// wears of that preset; from another look the preset's own value applies.
#[test]
fn an_omitted_tuning_keeps_what_the_pane_wears_of_that_preset() {
    let config: AppConfig = crate::config::embedded();
    let presets = bubble_presets::embedded();
    let (binding, _) = crate::bubble_asset_store::AssetBinding::bind(
        AssetBubblesStore::default().shared(),
        &config,
        ("metatrader-b3", "WINV26"),
        &presets,
        false,
    );
    let mut look = BubbleLook::open(
        (presets, bubble_presets::PresetSource::Embedded, None),
        &mut HeatmapConfig::default(),
    );
    look.bind(binding);
    let name = Some("mini index regions");
    let preset = look.tick_style(name).unwrap().unwrap();
    let faded = TickTuning { opacity: Some(0.6) };
    let worn = look.tick_style_tuned(name, faded, None).unwrap().unwrap();
    assert_eq!(worn, faded.apply(preset));
    let none = TickTuning::default();
    let kept = look.tick_style_tuned(name, none, Some(worn));
    assert_eq!(kept.unwrap().unwrap().opacity, 0.6, "worn, so kept");
    let other = TickBubbleStyle {
        max_radius: 40.0,
        ..worn
    };
    let fresh = look.tick_style_tuned(name, none, Some(other));
    assert_eq!(fresh.unwrap().unwrap(), preset, "another look's is not");
}

#[test]
fn a_recording_keeps_its_configured_owner_when_the_tab_does_not_offer_it() {
    let config: AppConfig = crate::config::embedded();
    assert_eq!(
        config.bubble_asset("hyperliquid", "BTCUSDT"),
        config.bubble_asset("binance", "BTCUSDT")
    );
    assert_ne!(config.bubble_asset("hyperliquid", "BTC").key, "BTCUSDT");
}

/// A presets file whose copy of a shipped look was saved before the look
/// carried Trail spheres still offers that look to the Trail, with the
/// shipped spheres.
#[test]
fn a_shipped_look_saved_without_spheres_still_offers_the_shipped_ones() {
    const REGIONS: &str = "mini index regions";
    let older = include_str!("../../tests/fixtures/bubbles-older-presets.toml");
    let presets = bubble_presets::parse(older).unwrap();
    assert_eq!(presets.own(REGIONS).unwrap().tick_bubbles, None);
    let shipped = bubble_presets::shipped().own(REGIONS).unwrap().tick_bubbles;
    assert!(shipped.is_some());
    let (binding, _) = crate::bubble_asset_store::AssetBinding::bind(
        AssetBubblesStore::default().shared(),
        &crate::config::embedded(),
        ("binance", "BTCUSDT"),
        &presets,
        false,
    );
    let source = bubble_presets::PresetSource::Embedded;
    let mut look = BubbleLook::open((presets, source, None), &mut HeatmapConfig::default());
    look.bind(binding);
    assert!(look.tick_presets().iter().any(|name| name == REGIONS));
    assert_eq!(look.tick_style(Some(REGIONS)), Ok(shipped));
}
