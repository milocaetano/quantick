//! Bubble settings belong to an asset: what one market's tab changes never
//! dresses another market, and a market shown again comes back as it was left.
use super::*;
use quantick_layers::OrderflowSwitch;
use quantick_orderflow::LaneWindow;
use quantick_stores::bubble_asset_store::{AssetBinding, AssetBubblesStore, SharedAssetBubbles};
use quantick_stores::bubble_assets::{AssetBubbles, AssetSource};
use quantick_stores::bubble_presets::BubblePreset;

pub(super) fn shipped_config() -> AppConfig {
    toml::from_str(include_str!("../../../config/feeds.toml")).expect("shipped feeds parse")
}

pub(super) fn look(app: &QuantickApp) -> BubblePreset {
    let tape = app.active_tab().tape();
    BubblePreset::capture(tape.active_preset_for_test(), tape.cached_config())
}

fn candle_aggression(app: &QuantickApp) -> bool {
    app.active_tab()
        .flow_pane
        .layer_switched_on(ChartLayer::CandleAggression, &app.runtime.style)
}

/// The tab's own symbol switch, without a live feed behind it.
pub(super) fn select_market(app: &mut QuantickApp, feed: &str, symbol: &str) {
    let tab = app.active_tab_mut();
    tab.core.feed_id = feed.to_owned();
    tab.core.symbol = symbol.to_owned();
    tab.tape_mut().reset_for_symbol(symbol);
    with_config(app, |tab, config| {
        tab.apply_asset_bubbles_after_switch(config);
    });
}

#[test]
fn candle_aggression_switched_on_win_stays_with_win() {
    let mut app = app_on(shipped_config(), "metatrader-b3", "WINV26");
    switch_layer(&mut app, ChartLayer::CandleAggression, true);
    assert!(candle_aggression(&app));
    select_market(&mut app, "binance", "BTCUSDT");
    assert!(
        !candle_aggression(&app),
        "BTC does not inherit WIN's candle aggression"
    );
    select_market(&mut app, "metatrader-b3", "WINV26");
    assert!(candle_aggression(&app), "WIN gets its own switch back");
    select_market(&mut app, "metatrader-b3", "WDOX26");
    let asset = app.active_tab().tape().asset().expect("bound");
    assert_eq!(asset.key(), "WDOX26");
    assert_eq!(
        look(&app).name,
        "live lane pie",
        "an unlisted roll wears its tab feed's look"
    );
}

/// Two tabs, WIN and BTC: candle aggression switched on in the WIN tab is
/// WIN's, so a restart does not open the BTC tab with it.
#[test]
fn candle_aggression_on_a_win_tab_does_not_reach_a_btc_tab_after_a_restart() {
    let dir = crate::scratch::ScratchDir::new("asset-layers");
    let path = dir.join("chart-layers.toml");
    let mut win = app_on(shipped_config(), "metatrader-b3", "WINV26");
    win.runtime
        .workspace
        .files
        .set_chart_layers_path(path.clone());
    let mask = win
        .active_tab()
        .flow_pane
        .layer_read()
        .mask(&win.runtime.style);
    win.runtime.workspace.files.layers_mut().record(mask);
    switch_layer(&mut win, ChartLayer::CandleAggression, true);
    win.layers().maintain(&egui::Context::default());

    let mut btc = app_on(shipped_config(), "binance", "BTCUSDT");
    btc.runtime.workspace.files.set_chart_layers_path(path);
    btc.layers().restore();
    assert!(
        !candle_aggression(&btc),
        "the BTC tab opens without WIN's candle aggression"
    );
}

/// An old store's closed tape on a tab no mask has observed closes that tab and
/// stays in its asset's file; only when that tab is the active one does the Tape
/// layer save it, global as the switch is, and the file let go of it.
#[test]
fn an_inactive_tabs_old_closed_tape_is_never_lost_unapplied() {
    use quantick_orderflow::{LaneFold, LaneView};
    let dir = crate::scratch::ScratchDir::new("old-tape-inactive");
    let path = dir.join("chart-layers.toml");
    let mut app = app_on(shipped_config(), "metatrader-b3", "WINV26");
    app.runtime
        .workspace
        .files
        .set_chart_layers_path(path.clone());
    let config = shipped_config();
    let store = app.runtime.workspace.files.bubble_assets().clone();
    let (binding, mut settings) = AssetBinding::bind(
        store.clone(),
        &config,
        ("metatrader-b3", "WINV26"),
        app.active_tab().tape().bubble_presets(),
        false,
    );
    let key = binding.key().to_owned();
    settings.fold = LaneFold::Tape;
    app.active_tab_mut()
        .tape_mut()
        .bind_asset(binding, &settings);
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "BTCUSDT".to_owned(), None);
    assert_eq!(app.runtime.tabs.active_index(), 1, "WIN is inactive");
    let filed = |store: &SharedAssetBubbles| store.borrow().get(&key).map(|entry| entry.fold);

    maintain(&mut app);
    maintain(&mut app);
    let win = app.runtime.tabs.runtime_mut(0).tape().cached_config();
    assert_eq!(
        win.live_lane.view(),
        LaneView::CandlesOnly,
        "it opens closed"
    );
    assert_eq!(filed(&store), Some(LaneFold::Tape), "and is not lost");
    assert!(
        quantick_stores::chart_layers::load(&path, &crate::pane::registered_layers())
            .get(&ChartLayer::TapeChart)
            .is_none_or(|on| *on),
        "another tab's mask says nothing for it"
    );

    app.runtime.tabs.select(0);
    maintain(&mut app);
    assert_eq!(
        quantick_stores::chart_layers::load(&path, &crate::pane::registered_layers())
            .get(&ChartLayer::TapeChart),
        Some(&false),
        "the Tape layer saved it"
    );
    maintain(&mut app);
    assert_ne!(filed(&store), Some(LaneFold::Tape), "and the file let go");
}

pub(super) fn maintain(app: &mut QuantickApp) {
    app.layers().maintain(&egui::Context::default());
}

fn source(app: &QuantickApp) -> AssetSource {
    app.active_tab()
        .tape()
        .asset()
        .expect("a bound asset")
        .source()
}

/// Review round 1, finding 1: wheeling the tape's window moves the view.
/// It writes nothing and does not make the asset's settings its own.
#[test]
fn wheeling_the_tape_window_is_navigation_not_a_setting() {
    let mut app = app_on(shipped_config(), "metatrader-b3", "WINV26");
    let window = app.active_tab().tape().live_lane_window();
    app.active_tab_mut().tape_mut().zoom_live_lane(2.0);
    assert_ne!(app.active_tab().tape().live_lane_window(), window);
    maintain(&mut app);
    assert_eq!(source(&app), AssetSource::Declared);
    assert!(
        !crate::store_home::path(quantick_stores::bubble_assets::ASSETS_FILE).exists(),
        "navigation writes nothing"
    );

    // A window chosen on purpose is a setting, written once, even the one
    // the wheel already shows.
    let tape = app.active_tab_mut().tape_mut();
    let wheeled = tape.live_lane_window();
    tape.set_live_lane_window(wheeled);
    maintain(&mut app);
    assert_eq!(source(&app), AssetSource::Stored);
    assert!(crate::store_home::path(quantick_stores::bubble_assets::ASSETS_FILE).is_file());
    let tape = app.active_tab().tape();
    assert_eq!(tape.asset().expect("bound").unsaved(), None);
}

/// Test agent D2 (review round 2, finding 7): the launch window hook is
/// navigation for one run. It reaches the asset a replay switches the tab
/// to after the hook ran, and it files nothing.
#[test]
fn the_launch_window_hook_holds_through_a_switch_and_files_nothing() {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[("QUANTICK_TAPE_WINDOW", "90s")]),
        ..AppLaunch::default()
    };
    let (mut app, _evt, _cmd, _book) = test_app_with_launch(launch);
    let held = LaneWindow::Fixed { ms: 90_000 };
    assert_eq!(app.active_tab().tape().live_lane_window(), held);
    app.config = shipped_config();
    select_market(&mut app, "binance", "WINV26");
    let tape = app.active_tab().tape();
    assert_eq!(tape.asset().expect("bound").key(), "WIN*");
    assert!(tape.cached_config().native_tape(), "the WIN look is on");
    assert_eq!(tape.live_lane_window(), held, "the held window too");
    maintain(&mut app);
    assert_eq!(source(&app), AssetSource::Declared);
    assert!(
        !crate::store_home::path(quantick_stores::bubble_assets::ASSETS_FILE).exists(),
        "a launch hook writes nothing"
    );
}

/// Review of d326c7b7..99169799, finding 2: `QUANTICK_BUBBLES_AUTOSTART`
/// holds the aggression bubbles on for one run, like the window hook: it
/// reaches the asset a replay switches the tab to and is never filed, so
/// the trader's stored "bubbles off" survives an unrelated edit — until the
/// switch itself is set on purpose.
#[test]
fn the_bubbles_autostart_hook_holds_through_a_switch_and_files_nothing() {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[("QUANTICK_BUBBLES_AUTOSTART", "1")]),
        ..AppLaunch::default()
    };
    let (mut app, _evt, _cmd, _book) = test_app_with_launch(launch);
    assert!(app.active_tab().tape().bubbles_enabled());
    app.config = shipped_config();
    // The trader switched the mini index's bubbles off in an earlier run.
    let store = app.runtime.workspace.files.bubble_assets().clone();
    let presets = app.active_tab().tape().bubble_presets().clone();
    let win = ("metatrader-b3", "WINV26");
    let (_, declared) = AssetBinding::bind(store.clone(), &app.config, win, &presets, false);
    let off = AssetBubbles {
        bubbles: false,
        ..declared.clone()
    };
    assert!(store.borrow_mut().record("WIN*", &off, &declared));
    maintain(&mut app);
    let stored = || {
        AssetBubblesStore::load(crate::store_home::path(
            quantick_stores::bubble_assets::ASSETS_FILE,
        ))
        .get("WIN*")
        .cloned()
    };

    select_market(&mut app, "binance", "WINV26");
    let tape = app.active_tab().tape();
    assert_eq!(tape.asset().expect("bound").key(), "WIN*");
    assert!(tape.bubbles_enabled(), "held on through the switch");
    maintain(&mut app);
    assert_eq!(stored(), Some(off.clone()), "and filed nowhere");
    let tape = app.active_tab_mut().tape_mut();
    assert!(tape.edit_config(|config| config.volume_dots.ignore_opening_burst_in_scale = true));
    maintain(&mut app);
    let filed = stored().expect("WIN's settings");
    assert!(
        filed.look.volume_dot_ignore_opening_burst_in_scale,
        "an edit is filed"
    );
    assert!(!filed.bubbles, "the held switch is not");

    // Set on purpose, the switch is the trader's again: no longer held.
    app.active_tab_mut()
        .tape_mut()
        .switch_layer(OrderflowSwitch::Bubbles, false);
    maintain(&mut app);
    assert_eq!(stored().map(|win| win.bubbles), Some(false));
    select_market(&mut app, "binance", "BTCUSDT");
    select_market(&mut app, "binance", "WINV26");
    assert!(!app.active_tab().tape().bubbles_enabled(), "released");
}

/// Review round 2, finding 3: an export carries an edit no frame filed
/// yet, and says so when the disk would not take the per-asset settings.
#[test]
fn an_export_files_pending_edits_and_says_when_the_disk_refused_them() {
    let mut app = app_on(shipped_config(), "metatrader-b3", "WINV26");
    let tape = app.active_tab_mut().tape_mut();
    assert!(tape.edit_config(|config| config.volume_dots.ignore_opening_burst_in_scale = true));
    let file = crate::scratch::ScratchFile::new("asset-export", "workspace.qws.toml");
    app.workspace_bundle_adapter().export_workspace_to(&file);
    let tape = app.active_tab_mut().tape_mut();
    assert!(tape.edit_config(|config| config.volume_dots.ignore_opening_burst_in_scale = false));
    maintain(&mut app);
    app.workspace_bundle_adapter().import_workspace_from(&file);
    assert!(
        app.active_tab()
            .tape()
            .cached_config()
            .volume_dots
            .ignore_opening_burst_in_scale,
        "the unfiled edit was in the export"
    );
    assert_eq!(source(&app), AssetSource::Stored);

    let path = crate::store_home::path(quantick_stores::bubble_assets::ASSETS_FILE);
    let blocked = path.with_extension("toml.tmp");
    std::fs::create_dir_all(&blocked).expect("a folder where the write goes");
    assert!(
        app.active_tab_mut()
            .tape_mut()
            .set_ignore_flow_opening(true)
    );
    app.workspace_bundle_adapter().export_workspace_to(&file);
    let message = app
        .surfaces
        .toast
        .model_state
        .message()
        .unwrap_or_default()
        .to_owned();
    assert!(message.contains("as last saved"), "{message}");
    std::fs::remove_dir(&blocked).expect("the folder goes");
}
