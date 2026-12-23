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
        assert_eq!(
            look.tick_style(Some("Binance BTC Spot spheres")).is_ok(),
            allowed
        );
        assert_eq!(
            look.tick_style(None),
            Ok(None),
            "review #29: dropping spheres is always allowed"
        );
        assert!(look.tick_style(Some("missing")).is_err());
    }
}

/// Review finding 6: a look saved before peak spheres that otherwise
/// wears the mini index preset takes the preset's switch and radius; an
/// untick and an edited look stay as they are.
#[test]
fn a_saved_look_from_before_peak_spheres_wears_the_presets_switch() {
    let presets = bubble_presets::embedded();
    let preset = presets
        .get("mini index regions")
        .and_then(|preset| preset.tick_bubbles)
        .unwrap();
    assert!(preset.peaks());
    let look = BubbleLook::open(
        (presets, bubble_presets::PresetSource::Embedded, None),
        &mut HeatmapConfig::default(),
    );
    let wear = |style: TickBubbleStyle| {
        let mut config = HeatmapConfig::default();
        config.volume_dots.tick_bubbles = Some(style);
        look.adopt_preset_peaks(&mut config);
        config.volume_dots.tick_bubbles.unwrap()
    };
    let saved = TickBubbleStyle {
        peak_spheres: None,
        ..preset
    };
    assert_eq!(wear(saved), preset);
    let unticked = TickBubbleStyle {
        peak_spheres: Some(false),
        ..saved
    };
    assert_eq!(wear(unticked), unticked);
    let edited = TickBubbleStyle {
        opacity: 0.5,
        ..saved
    };
    assert_eq!(wear(edited), edited);
}

/// Review finding 7: setting one field of the preset a pane wears keeps
/// the other as worn; from another look the preset's own value applies.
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
    let unticked = TickTuning {
        peak_spheres: Some(false),
        ..TickTuning::default()
    }
    .apply(preset);
    let opacity = TickTuning {
        opacity: Some(0.6),
        ..TickTuning::default()
    };
    let worn = look.tick_style_tuned(name, opacity, Some(unticked));
    let worn = worn.unwrap().unwrap();
    assert_eq!(worn.peak_spheres, Some(false), "the untick is kept");
    assert_eq!(worn.opacity, 0.6);
    let other = TickBubbleStyle {
        max_radius: 40.0,
        ..unticked
    };
    let fresh = look.tick_style_tuned(name, opacity, Some(other));
    assert_eq!(fresh.unwrap().unwrap().peak_spheres, preset.peak_spheres);
    // Test agent D4: the other direction, peak spheres alone keep the
    // opacity the pane tuned.
    let peaks_only = TickTuning {
        peak_spheres: Some(true),
        ..TickTuning::default()
    };
    let retick = look.tick_style_tuned(name, peaks_only, Some(worn));
    let retick = retick.unwrap().unwrap();
    assert_eq!((retick.peak_spheres, retick.opacity), (Some(true), 0.6));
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
