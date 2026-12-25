//! A crypto tab reopens on the look its window filed to disk.
use super::*;
use quantick_orderflow::LaneWindow;
use quantick_stores::bubble_presets::BubblePreset;

fn shipped_config() -> AppConfig {
    toml::from_str(include_str!("../../../config/feeds.toml")).expect("shipped feeds parse")
}

fn appearance(app: &QuantickApp) -> BubblePreset {
    let tape = app.active_tab().tape();
    BubblePreset::capture(tape.look().look_name(), tape.cached_config())
}

fn customize_crypto(app: &mut QuantickApp) -> BubblePreset {
    let tape = app.active_tab_mut().tape_mut();
    assert!(tape.edit_config(quantick_session::pane_flow::test_support::wear_prints));
    tape.set_live_lane_window(LaneWindow::Fixed { ms: 17_000 });
    appearance(app)
}

#[test]
fn a_crypto_tab_reopens_on_its_filed_custom_look() {
    for (feed, symbol) in [("binance", "BTCUSDT"), ("hyperliquid", "BTC")] {
        let mut app = app_on(shipped_config(), feed, symbol);
        let before = customize_crypto(&mut app);
        app.layers().maintain(false);
        // What a restart runs for the tab it opens: the store read back.
        let path = crate::store_home::path(quantick_stores::bubble_assets::ASSETS_FILE);
        let reread = quantick_stores::bubble_asset_store::AssetBubblesStore::load(path).shared();
        with_config(&mut app, |tab, config| {
            tab.bind_asset_bubbles(config, &reread)
        });
        assert_eq!(appearance(&app), before);
    }
}
