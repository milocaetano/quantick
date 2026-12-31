//! Per-asset modes the config switches on (`symbol_asset_modes`): which
//! assets wear tick spheres, the unit their sizes count, and the key their
//! saved look lives under. No symbol, feed id or provider in code decides
//! any of it.

use super::*;
use crate::bubble_assets::{ASSETS_FILE, save_to};
use crate::bubble_look::BubbleLook;
use crate::bubble_presets;
use crate::config::AssetMode;
use crate::scratch::ScratchDir;
use quantick_orderflow::HeatmapConfig;

/// The look every crypto market opens on and resets to.
const CRYPTO_DEFAULT: &str = "Crypto default";

fn shipped() -> AppConfig {
    crate::config::embedded()
}

fn mode(unit: &str) -> AssetMode {
    AssetMode {
        quantity_unit: unit.to_owned(),
        look_key: None,
    }
}

fn feed<'a>(config: &'a mut AppConfig, id: &str) -> &'a mut crate::config::FeedConfig {
    config.feeds.iter_mut().find(|feed| feed.id == id).unwrap()
}

/// The shipped config with the mode switched off for ETHUSDT and
/// Hyperliquid's BTC and ETH: the assets these tests use as "no mode".
fn mode_less() -> AppConfig {
    let mut config = shipped();
    feed(&mut config, "binance")
        .symbol_asset_modes
        .remove("ETHUSDT");
    let hyperliquid = feed(&mut config, "hyperliquid");
    for symbol in ["BTC", "ETH"] {
        hyperliquid.symbol_asset_modes.remove(symbol);
    }
    config
}

/// [`mode_less`], with ETHUSDT and Hyperliquid's BTC switched back on by
/// config alone.
fn opted_in() -> AppConfig {
    let mut config = mode_less();
    let binance = feed(&mut config, "binance");
    binance
        .symbol_asset_modes
        .insert("ETHUSDT".to_owned(), mode("ETH"));
    let hyperliquid = feed(&mut config, "hyperliquid");
    hyperliquid
        .symbol_asset_modes
        .insert("BTC".to_owned(), mode("BTC"));
    config
}

/// Hyperliquid also offering BTCUSDT on a look of its own, with the mode
/// switched on for it: a market whose key the mode moves off main's.
fn venue_config() -> AppConfig {
    let mut config = shipped();
    let other = feed(&mut config, "hyperliquid");
    other.symbols.push("BTCUSDT".to_owned());
    other
        .symbol_bubble_presets
        .insert("BTCUSDT".to_owned(), "mini index regions".to_owned());
    other
        .symbol_asset_modes
        .insert("BTCUSDT".to_owned(), mode("BTC"));
    config
}

fn bind(
    store: &SharedAssetBubbles,
    config: &AppConfig,
    feed: &str,
    symbol: &str,
) -> (AssetBinding, AssetBubbles) {
    AssetBinding::bind(
        store.clone(),
        config,
        (feed, symbol),
        &bubble_presets::embedded(),
        false,
    )
}

fn look(config: &AppConfig, feed: &str, symbol: &str) -> (BubbleLook, HeatmapConfig) {
    let mut screen = HeatmapConfig::default();
    let mut look = BubbleLook::open(
        (
            bubble_presets::embedded(),
            bubble_presets::PresetSource::Embedded,
            None,
        ),
        &mut screen,
    );
    let (binding, settings) = bind(&AssetBubblesStore::default().shared(), config, feed, symbol);
    look.bind(binding);
    look.wear(&settings, false, &mut screen);
    (look, screen)
}

/// A view of `market` wearing its asset's look from `store`, over presets
/// already parsed, for the tests that open many.
fn wearing(
    store: &SharedAssetBubbles,
    presets: &bubble_presets::BubblePresetFile,
    config: &AppConfig,
    market: (&str, &str),
) -> (BubbleLook, HeatmapConfig) {
    let mut screen = HeatmapConfig::default();
    let document = (
        presets.clone(),
        bubble_presets::PresetSource::Embedded,
        None,
    );
    let mut look = BubbleLook::open(document, &mut screen);
    let (binding, settings) = AssetBinding::bind(store.clone(), config, market, presets, false);
    look.bind(binding);
    look.wear(&settings, false, &mut screen);
    (look, screen)
}

/// The store at `path`, as the app opens it: read, then migrated once.
fn open(path: &std::path::Path, config: &AppConfig) -> SharedAssetBubbles {
    let mut store = AssetBubblesStore::load(path.to_path_buf());
    store.migrate_identities(config);
    store.shared()
}

#[test]
fn the_shipped_config_switches_the_mode_on_for_every_crypto_market_and_the_mini_index() {
    let config = shipped();
    let spot = config.bubble_asset("binance", "BTCUSDT");
    let perp = config.bubble_asset("binance-futures", "BTCUSDT.p");
    let mini = config.bubble_asset("metatrader-b3", "WINV26");
    assert_eq!(spot.key, "BTCUSDT", "the key main always saved it under");
    assert_eq!(perp.key, "binance-futures:BTCUSDT.p", "feed id and symbol");
    assert_eq!(
        mini.key, "WIN*",
        "the family key its saved look always used"
    );
    assert_eq!(mini.preset.as_deref(), Some("mini index regions"));
    assert_eq!(mini.mode.as_ref().unwrap().quantity_unit, "contracts");
    let eth = config.bubble_asset("binance", "ETHUSDT");
    let hyperliquid_eth = config.bubble_asset("hyperliquid", "ETH");
    for (asset, unit) in [
        (&spot, "BTC"),
        (&perp, "BTC"),
        (&eth, "ETH"),
        (&hyperliquid_eth, "ETH"),
    ] {
        assert_eq!(
            asset.preset.as_deref(),
            Some(CRYPTO_DEFAULT),
            "{}",
            asset.key
        );
        assert_eq!(
            asset.mode.as_ref().unwrap().quantity_unit,
            unit,
            "{}",
            asset.key
        );
    }
    let mut on = Vec::new();
    for offering in &config.feeds {
        for symbol in &offering.symbols {
            if config.bubble_asset(&offering.id, symbol).mode.is_some() {
                on.push(format!("{}/{symbol}", offering.id));
            }
        }
    }
    assert_eq!(
        on,
        [
            "binance/BTCUSDT",
            "binance/ETHUSDT",
            "binance-futures/BTCUSDT.p",
            "hyperliquid/BTC",
            "hyperliquid/ETH",
            "hyperliquid/HYPE",
            "hyperliquid/SOL",
            "hyperliquid/ZEC",
            "metatrader-b3/WIN$N",
            "metatrader-b3/WINV26",
            "metatrader-b3/WINZ26",
            "metatrader-b3/WING27",
        ],
        "the mini dollar beside the mini index keeps no mode"
    );
    assert_eq!(
        config.bubble_asset("binance", "BTCUSDT.p"),
        perp,
        "a perpetual recording remains its market"
    );
    assert_eq!(
        config.bubble_asset("binance-futures", "BTCUSDT"),
        spot,
        "a spot recording remains its market"
    );
}

#[test]
fn any_other_asset_gets_the_mode_by_config_alone() {
    assert!(
        mode_less()
            .bubble_asset("binance", "ETHUSDT")
            .mode
            .is_none()
    );
    assert_eq!(mode_less().bubble_asset("hyperliquid", "BTC").key, "BTC");
    let config = opted_in();
    let eth = config.bubble_asset("binance", "ETHUSDT");
    assert_eq!(eth.key, "binance:ETHUSDT");
    assert_eq!(eth.mode.unwrap().quantity_unit, "ETH");
    let btc = config.bubble_asset("hyperliquid", "BTC");
    assert_eq!(btc.key, "hyperliquid:BTC");
    assert_eq!(btc.mode.unwrap().quantity_unit, "BTC");
    let mut keyed = config.clone();
    feed(&mut keyed, "binance")
        .symbol_asset_modes
        .get_mut("ETHUSDT")
        .unwrap()
        .look_key = Some("ETH-spot".to_owned());
    assert_eq!(keyed.bubble_asset("binance", "ETHUSDT").key, "ETH-spot");
    assert!(keyed.validate().is_ok());
}

#[test]
fn a_mode_names_an_offered_symbol_a_unit_and_a_usable_key() {
    for (key, unit, look_key, refusal) in [
        ("NOSUCH", "ETH", None, "matches none of the symbols"),
        ("ETHUSDT", " ", None, "empty quantity_unit"),
        ("ETHUSDT", "ETH", Some(" "), "empty look_key"),
    ] {
        let mut config = shipped();
        feed(&mut config, "binance").symbol_asset_modes.insert(
            key.to_owned(),
            AssetMode {
                quantity_unit: unit.to_owned(),
                look_key: look_key.map(str::to_owned),
            },
        );
        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains(refusal), "{key}: {error}");
    }
    let typo = crate::config::EMBEDDED_DEFAULT.replace(
        "symbol_asset_modes = { \"BTCUSDT\" = {",
        "symbol_asset_modes = { \"BTCUSDT\" = { quantity_units = \"BTC\",",
    );
    assert_ne!(typo, crate::config::EMBEDDED_DEFAULT);
    let error = toml::from_str::<AppConfig>(&typo).unwrap_err().to_string();
    assert!(
        error.contains("quantity_units"),
        "a misspelt mode key is refused: {error}"
    );
}

#[test]
fn tick_choices_and_the_unit_follow_the_mode() {
    let config = opted_in();
    for (feed, symbol, unit) in [
        ("binance", "BTCUSDT", Some("BTC")),
        ("binance-futures", "BTCUSDT.p", Some("BTC")),
        ("binance", "ETHUSDT", Some("ETH")),
        ("hyperliquid", "BTC", Some("BTC")),
        ("hyperliquid", "ETH", None),
        ("metatrader-b3", "WIN$N", Some("contracts")),
        ("metatrader-b3", "WDO$N", None),
    ] {
        let (look, _) = look(&config, feed, symbol);
        assert_eq!(look.quantity_unit(), unit, "{feed}/{symbol}");
        assert_eq!(!look.tick_presets().is_empty(), unit.is_some());
        assert_eq!(
            look.tick_style(Some(CRYPTO_DEFAULT)).is_ok(),
            unit.is_some(),
            "{feed}/{symbol}"
        );
        assert_eq!(
            look.tick_style(None),
            Ok(None),
            "dropping spheres is always allowed"
        );
        assert!(look.tick_style(Some("missing")).is_err());
        let hint = look.tick_hint();
        match unit {
            Some(unit) => assert!(hint.contains(&format!("quantity in {unit}")), "{hint}"),
            None => assert!(!hint.contains("quantity in"), "{hint}"),
        }
    }
}

/// The Trail is not a whole look's: a pick leaves the style it wears (the
/// spheres, or none) and leaves it shown or hidden as it was, on every asset.
#[test]
fn a_whole_preset_pick_leaves_the_trail_as_it_was() {
    let config = mode_less();
    for (feed, symbol) in [
        ("binance", "BTCUSDT"),
        ("binance-futures", "BTCUSDT.p"),
        ("binance", "ETHUSDT"),
        ("metatrader-b3", "WIN$N"),
    ] {
        for tape_only in [false, true] {
            let (mut look, mut screen) = look(&config, feed, symbol);
            screen.live_lane.tape_only = tape_only;
            screen.live_lane.width_share = 0.37;
            let (worn, window) = (screen.volume_dots.tick_bubbles, screen.live_lane.window);
            for name in [CRYPTO_DEFAULT, "mini index regions"] {
                let at = format!("{feed}/{symbol}, {name}, tape only {tape_only}");
                assert!(look.apply_preset(name, &mut screen), "{at}");
                assert_eq!(screen.volume_dots.tick_bubbles, worn, "{at}");
                assert_eq!(screen.live_lane.tape_only, tape_only, "{at}");
                assert_eq!(
                    (screen.live_lane.window, screen.live_lane.width_share),
                    (window, 0.37),
                    "{at}: the Tape's window and width are the trader's"
                );
                assert!(screen.live_lane.enabled, "{at}: the Tape is still drawn");
            }
        }
    }
    let mut declared = mode_less();
    feed(&mut declared, "binance")
        .symbol_bubble_presets
        .insert("ETHUSDT".to_owned(), CRYPTO_DEFAULT.to_owned());
    let (_, opened) = bind(
        &AssetBubblesStore::default().shared(),
        &declared,
        "binance",
        "ETHUSDT",
    );
    assert_eq!(opened.look.name, CRYPTO_DEFAULT);
    assert_eq!(
        opened.look.tick_bubbles, None,
        "a declared look brings no spheres without the mode"
    );
}

/// Review round 2, R2-1: a whole preset leaves the spheres the look wears
/// exactly as they were, whatever the preset carries or lacks, and brings
/// none to a look that wears none. Both doors (the picker's and the control
/// call's) leave the same screen.
#[test]
fn a_whole_preset_leaves_the_looks_own_spheres_through_both_doors() {
    let (config, presets) = (mode_less(), bubble_presets::embedded());
    for market in [
        ("binance", "BTCUSDT"),
        ("binance-futures", "BTCUSDT.p"),
        ("binance", "ETHUSDT"),
    ] {
        let open = || {
            wearing(
                &AssetBubblesStore::default().shared(),
                &presets,
                &config,
                market,
            )
        };
        let ((mut by_pick, mut picked), (mut by_name, mut named)) = (open(), open());
        let worn = picked.volume_dots.tick_bubbles;
        for name in [CRYPTO_DEFAULT, "mini index regions"] {
            assert!(by_pick.apply_preset(name, &mut picked));
            by_name.apply_named_preset(name, &mut named).unwrap();
            for (door, screen) in [("apply_preset", &picked), ("apply_named_preset", &named)] {
                assert_eq!(
                    screen.volume_dots.tick_bubbles, worn,
                    "{market:?}: {door}({name})"
                );
            }
        }
    }
}

/// Review round 2, R2-1, end to end: a volume chart and a tick chart of one
/// asset share its look through the store. The volume chart is given no
/// spheres, and what its pick files for the asset must not take the tick
/// chart's, which adopts the filed look.
#[test]
fn volume_chart_whole_preset_pick_leaves_the_tick_charts_spheres() {
    let (config, presets) = (shipped(), bubble_presets::embedded());
    for name in [CRYPTO_DEFAULT, "mini index regions"] {
        let store = AssetBubblesStore::default().shared();
        let pane = || wearing(&store, &presets, &config, ("binance", "BTCUSDT"));
        let ((mut tick, mut tick_screen), (mut volume, mut volume_screen)) = (pane(), pane());
        let spheres = tick_screen.volume_dots.tick_bubbles;
        assert!(spheres.is_some(), "BTC wears its declared spheres");

        volume.apply_named_preset(name, &mut volume_screen).unwrap();
        volume.sync(&volume_screen, false, false);
        let filed = tick.sync(&tick_screen, false, false);
        if name == "mini index regions" {
            assert!(filed.is_some(), "a pick that changes the look files it");
        }
        if let Some(adopted) = filed {
            tick.wear(&adopted.settings, !adopted.lane_moved, &mut tick_screen);
        }
        assert_eq!(
            tick_screen.volume_dots.tick_bubbles, spheres,
            "{name}: the tick chart keeps its spheres"
        );
        assert_eq!(
            volume_screen.volume_dots.tick_bubbles, spheres,
            "{name}: and so does the look the volume chart files"
        );
    }
}

/// Review round 1 #4: a sphere preset worn without its spheres reads back as
/// itself, so picking the same one again is a no-op: no change, no edit for
/// the asset to file, no status.
#[test]
fn reapplying_a_sphere_preset_without_its_spheres_changes_nothing() {
    let (mut look, mut screen) = look(&mode_less(), "binance", "ETHUSDT");
    let pick = |look: &mut BubbleLook, screen: &mut HeatmapConfig| {
        look.apply_named_preset(CRYPTO_DEFAULT, screen)
    };
    assert_eq!(pick(&mut look, &mut screen), Ok(true));
    assert_eq!(screen.volume_dots.tick_bubbles, None);
    look.sync(&screen, false, false);
    assert!(!look.asset().unwrap().edited());
    let (before, status) = (screen.clone(), look.status().map(str::to_owned));

    assert_eq!(pick(&mut look, &mut screen), Ok(false));
    assert_eq!(screen, before);
    assert!(!look.asset().unwrap().edited(), "nothing to file");
    assert_eq!(look.status().map(str::to_owned), status);
}

#[test]
fn venue_identity_is_market_specific_and_current_feed_presets_cannot_leak() {
    let config = venue_config();
    let spot = config.bubble_asset("binance", "BTCUSDT");
    let other = config.bubble_asset("hyperliquid", "BTCUSDT");
    assert_eq!(other.key, "hyperliquid:BTCUSDT");
    assert_ne!(other.key, spot.key);
    assert_eq!(other.preset.as_deref(), Some("mini index regions"));
    assert_eq!(spot.preset.as_deref(), Some(CRYPTO_DEFAULT));
}

#[test]
fn futures_is_selectable_without_changing_spot_startup_and_refuses_bad_aliases() {
    let mut config = shipped();
    config.register_installed_plugins(&crate::config::config_tests::shipped_plugins());
    assert_eq!(config.default_feed, "binance");
    assert_eq!(config.default_symbol, "BTCUSDT");
    let future = config.feed("binance-futures").unwrap();
    assert_eq!(future.provider, "binance-futures");
    assert_eq!(future.symbols, ["BTCUSDT.p"]);
    assert!(config.validate().is_ok());
    for invalid in ["BTCUSDT", "btcusdt.p", "BTCUSDT.P", "BTC USDT.p"] {
        let mut invalid_config = config.clone();
        let futures = feed(&mut invalid_config, "binance-futures");
        futures.symbols = vec![invalid.to_owned()];
        futures.symbol_bubble_presets.clear();
        futures.symbol_asset_modes.clear();
        let error = invalid_config.validate().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("requires symbols of upper-case letters and digits ending in '.p'"),
            "{error}"
        );
    }
}

#[test]
fn legacy_look_survives_a_moved_key_through_spot_edits_resets_and_restarts() {
    let dir = ScratchDir::new("asset-mode-legacy-venue");
    let path = dir.join(ASSETS_FILE);
    let config = venue_config();
    let mut file = AssetBubblesFile::default();
    let mut legacy = AssetBubbles::declared(
        bubble_presets::embedded()
            .get("mini index regions")
            .unwrap(),
        false,
    );
    legacy.look.bubbles.max_radius = 21.0;
    file.assets.insert("BTCUSDT".to_owned(), legacy.clone());
    save_to(&path, &file).unwrap();
    let store = open(&path, &config);
    let (mut spot, opened) = bind(&store, &config, "binance", "BTCUSDT");
    let (mut other, preserved) = bind(&store, &config, "hyperliquid", "BTCUSDT");
    assert_eq!(opened, legacy, "spot's key did not move");
    assert_eq!(preserved, legacy, "the moved key starts on the old look");
    let mut edit = opened;
    edit.look.bubbles.max_radius = 29.0;
    spot.note_edit();
    assert!(spot.file(edit.clone()));
    assert_eq!(
        other.adoption(),
        None,
        "spot edits never reach another venue"
    );
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
    let restarted = open(&path, &config);
    assert_eq!(
        bind(&restarted, &config, "hyperliquid", "BTCUSDT").1,
        legacy
    );
    assert_eq!(bind(&restarted, &config, "binance", "BTCUSDT").1, edit);
    let other_default = other.declared.clone();
    other.note_edit();
    assert!(other.file(other_default.clone()));
    spot.note_edit();
    assert!(spot.file(spot.declared.clone()));
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
    let restarted = open(&path, &config);
    assert_eq!(
        bind(&restarted, &config, "hyperliquid", "BTCUSDT").1,
        other_default,
        "a reset is not undone by the move"
    );
    assert_eq!(
        bind(&restarted, &config, "binance", "BTCUSDT").1,
        spot.declared
    );
}

#[test]
fn saving_off_moves_with_the_key_and_stays_local_to_the_venue() {
    let dir = ScratchDir::new("asset-mode-saving-off");
    let path = dir.join(ASSETS_FILE);
    let config = venue_config();
    let mut file = AssetBubblesFile::default();
    file.save_changes_off.insert("BTCUSDT".to_owned());
    save_to(&path, &file).unwrap();
    let store = open(&path, &config);
    let (spot, _) = bind(&store, &config, "binance", "BTCUSDT");
    let (mut other, opened) = bind(&store, &config, "hyperliquid", "BTCUSDT");
    let (mut other_tab, _) = bind(&store, &config, "hyperliquid", "BTCUSDT");
    assert!(!spot.saves_changes());
    assert!(!other.saves_changes());
    assert!(
        bind(&store, &config, "binance-futures", "BTCUSDT.p")
            .0
            .saves_changes()
    );
    let mut edit = opened.clone();
    edit.look.bubbles.max_radius = 31.0;
    other.note_edit();
    assert!(!other.file(edit.clone()));
    assert_eq!(other_tab.adoption(), None);
    assert_eq!(other.on_screen(), &edit);
}

#[test]
fn a_moved_key_keeps_a_look_already_stored_under_it() {
    let dir = ScratchDir::new("asset-mode-already-scoped");
    let path = dir.join(ASSETS_FILE);
    let config = venue_config();
    let key = config.bubble_asset("hyperliquid", "BTCUSDT").key;
    let mut file = AssetBubblesFile::default();
    let legacy = AssetBubbles::declared(
        bubble_presets::embedded()
            .get("mini index regions")
            .unwrap(),
        false,
    );
    let scoped = AssetBubbles::declared(
        bubble_presets::embedded().get(CRYPTO_DEFAULT).unwrap(),
        false,
    );
    file.assets.insert("BTCUSDT".to_owned(), legacy);
    file.assets.insert(key, scoped.clone());
    file.save_changes_off.insert("BTCUSDT".to_owned());
    save_to(&path, &file).unwrap();
    let store = open(&path, &config);
    let (other, restored) = bind(&store, &config, "hyperliquid", "BTCUSDT");
    assert_eq!(restored, scoped);
    assert!(other.saves_changes());
}

#[test]
fn tick_calibration_survives_restart_without_replacing_a_saved_tape() {
    let dir = ScratchDir::new("asset-mode-tick-settings");
    let path = dir.join(ASSETS_FILE);
    let config = venue_config();
    let store = open(&path, &config);
    let (mut spot, mut saved) = bind(&store, &config, "binance", "BTCUSDT");
    saved.look.bubbles.max_radius = 48.0;
    saved.look.volume_dot_full_quantity = 120.0;
    saved.look.tick_bubbles = None;
    spot.note_edit();
    assert!(spot.file(saved.clone()));
    let (_, reopened) = bind(&store, &config, "binance", "BTCUSDT");
    assert_eq!(
        reopened, saved,
        "new presets preserve an existing saved look"
    );
    let mut spheres = saved.clone();
    spheres.look.tick_bubbles = bubble_presets::embedded()
        .get(CRYPTO_DEFAULT)
        .unwrap()
        .tick_bubbles;
    // Calibrated off the shipped spheres, which the perpetual opens on too:
    // what reaches only spot is told apart from what every crypto market wears.
    spheres.look.tick_bubbles.as_mut().unwrap().max_radius = 40.0;
    spot.note_edit();
    assert!(spot.file(spheres.clone()));
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
    let restart = open(&path, &config);
    assert_eq!(bind(&restart, &config, "binance", "BTCUSDT").1, spheres);
    assert_ne!(
        bind(&restart, &config, "binance-futures", "BTCUSDT.p")
            .1
            .look
            .tick_bubbles,
        spheres.look.tick_bubbles
    );
    assert_ne!(
        bind(&restart, &config, "hyperliquid", "BTCUSDT")
            .1
            .look
            .bubbles
            .max_radius,
        48.0
    );
}

/// Review #14: the move runs when the store is read, before any view binds,
/// and asks for a write only when a copy lands. The written file carries the
/// record of the move; a file with nothing to move is left exactly as it was.
#[test]
fn the_move_runs_at_load_and_writes_only_when_a_copy_lands() {
    let dir = ScratchDir::new("asset-mode-move-at-load");
    let path = dir.join(ASSETS_FILE);
    let mut legacy = AssetBubbles::declared(
        bubble_presets::embedded()
            .get("mini index regions")
            .unwrap(),
        false,
    );
    legacy.look.bubbles.max_radius = 23.0;
    let mut file = AssetBubblesFile::default();
    file.assets.insert("BTCUSDT".to_owned(), legacy.clone());
    save_to(&path, &file).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();

    // The shipped config moves no key that holds a look: nothing to write.
    let shipped_store = open(&path, &shipped());
    assert_eq!(shipped_store.borrow_mut().flush(), None);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // Binding alone moves nothing any more.
    let config = venue_config();
    let unmigrated = AssetBubblesStore::load(path.clone()).shared();
    let _ = bind(&unmigrated, &config, "hyperliquid", "BTCUSDT");
    assert_eq!(unmigrated.borrow().get("hyperliquid:BTCUSDT"), None);
    assert_eq!(unmigrated.borrow_mut().flush(), None);

    // Read with a moved key: copied before any view, written once, marked.
    let store = open(&path, &config);
    assert_eq!(store.borrow().get("hyperliquid:BTCUSDT"), Some(&legacy));
    assert_eq!(
        store.borrow().get("BTCUSDT"),
        Some(&legacy),
        "the old key stays"
    );
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
    let written = std::fs::read_to_string(&path).unwrap();
    let settled = crate::bubble_assets::parse(&written).unwrap().moved_keys;
    assert!(settled.contains("hyperliquid:BTCUSDT"), "{written}");
    assert!(
        written.contains("version = 1"),
        "main's format version: {written}"
    );
    let again = open(&path, &config);
    assert_eq!(again.borrow_mut().flush(), None, "migrated once");
}

/// Review round 1 #2: each move is settled on its own, so a mode the config
/// switches on after the first migration still carries its asset's look over.
/// Its log line is read back in `tests/asset_key_move_log.rs`, alone in its
/// process: this binary has many threads moving keys, and `tracing` decides
/// whether a line is wanted from the first thread that reaches it.
#[test]
fn a_mode_added_after_the_first_migration_still_moves_its_look() {
    let dir = ScratchDir::new("asset-mode-added-later");
    let path = dir.join(ASSETS_FILE);
    let mut btc = AssetBubbles::declared(
        bubble_presets::embedded()
            .get("mini index regions")
            .unwrap(),
        false,
    );
    btc.look.bubbles.max_radius = 23.0;
    let mut eth = btc.clone();
    eth.look.bubbles.max_radius = 27.0;
    let mut file = AssetBubblesFile::default();
    file.assets.insert("BTCUSDT".to_owned(), btc.clone());
    file.assets.insert("ETHUSDT".to_owned(), eth.clone());
    save_to(&path, &file).unwrap();
    let first = open(&path, &venue_config());
    assert_eq!(first.borrow().get("hyperliquid:BTCUSDT"), Some(&btc));
    assert_eq!(first.borrow_mut().flush(), Some(Ok(())));

    // Feeds.toml later switches a mode on for ETHUSDT on the same venue.
    let mut later = venue_config();
    let other = feed(&mut later, "hyperliquid");
    other.symbols.push("ETHUSDT".to_owned());
    other
        .symbol_bubble_presets
        .insert("ETHUSDT".to_owned(), "mini index regions".to_owned());
    other
        .symbol_asset_modes
        .insert("ETHUSDT".to_owned(), mode("ETH"));
    let store = open(&path, &later);

    assert_eq!(store.borrow().get("hyperliquid:ETHUSDT"), Some(&eth));
    assert_eq!(store.borrow().get("hyperliquid:BTCUSDT"), Some(&btc));
    assert_eq!(store.borrow_mut().flush(), Some(Ok(())));
}

/// Review #14, the trader alternates this build and main (ef882174) on one
/// store. The fixture is main's own rewrite of a file this build migrated:
/// main's loader read that file whole (all three looks, the save-off
/// switch), the trader's WIN edit there set 20, and main wrote it back. This
/// build reads main's file with every look, and the re-check the missing
/// record causes copies nothing over a look main kept.
#[test]
fn a_file_main_rewrote_reads_back_whole() {
    let dir = ScratchDir::new("asset-mode-main-rewrite");
    let path = dir.join(ASSETS_FILE);
    // Its BTC looks under the kept name: a removed one moves on load.
    let written = MAIN_REWRITE.replace("Binance BTC Spot spheres", CRYPTO_DEFAULT);
    std::fs::write(&path, &written).unwrap();
    let file = crate::bubble_assets::parse(&written).expect("main's file reads here");
    assert_eq!(
        file.assets.keys().collect::<Vec<_>>(),
        ["BTCUSDT", "WIN*", "hyperliquid:BTCUSDT"]
    );
    assert_eq!((file.version, file.moved_keys.len()), (1, 0));
    assert!(file.save_changes_off.contains("WDO$N"));
    assert_eq!(file.get("WIN*").unwrap().look.bubbles.max_radius, 20.0);
    // Main keeps every look but drops the look fields it does not know,
    // so the BTC looks come back without their spheres (reported in A4).
    assert_eq!(file.get("BTCUSDT").unwrap().look.tick_bubbles, None);
    let store = open(&path, &venue_config());
    for key in ["BTCUSDT", "WIN*", "hyperliquid:BTCUSDT"] {
        assert_eq!(store.borrow().get(key), file.get(key), "{key}");
    }
    assert_eq!(
        store.borrow_mut().flush(),
        None,
        "nothing moved over a kept look"
    );
}

/// A store as main (ef882174) writes it: format version 1, its own fields and
/// none of this build's. Written by main's `save_to` in a scratch worktree.
const MAIN_REWRITE: &str = include_str!("../tests/fixtures/bubble-assets-main-rewrite.toml");

/// A hand is offered its venue's looks: the ones its own feed declares
/// first, then those no feed declares, never another venue's. The look worn
/// is always there, and a feed declaring nothing offers every look.
#[test]
fn an_asset_is_offered_its_venues_looks_and_always_the_one_it_wears() {
    let mut presets = bubble_presets::embedded();
    presets.upsert(bubble_presets::BubblePreset::capture(
        "mine",
        &HeatmapConfig::default(),
    ));
    let offered = |config: &AppConfig, feed: &str, symbol: &str, worn: Option<&str>| {
        let store = AssetBubblesStore::default().shared();
        let (mut look, mut screen) = wearing(&store, &presets, config, (feed, symbol));
        if let Some(name) = worn {
            assert!(look.apply_preset(name, &mut screen));
        }
        let names: Vec<String> = (look.offered_looks().iter())
            .map(|preset| preset.name.clone())
            .collect();
        names
    };
    let has = |names: &[String], name: &str| names.iter().any(|offered| offered == name);
    let mut undeclared = shipped();
    let b3 = feed(&mut undeclared, "metatrader-b3");
    (b3.bubble_preset, b3.symbol_bubble_presets) = (None, Default::default());
    let all = presets.presets.len();
    let b3 = ("metatrader-b3", "WIN$N");
    for (config, (feed, symbol), worn, first, shown, hidden) in [
        (
            shipped(),
            b3,
            None,
            "mini index regions",
            "mine",
            Some(CRYPTO_DEFAULT),
        ),
        (
            shipped(),
            ("binance", "BTCUSDT"),
            None,
            CRYPTO_DEFAULT,
            "mine",
            Some("mini index regions"),
        ),
        (
            shipped(),
            ("hyperliquid", "BTC"),
            None,
            CRYPTO_DEFAULT,
            "mine",
            Some("mini index regions"),
        ),
        (
            shipped(),
            b3,
            Some(CRYPTO_DEFAULT),
            "mini index regions",
            CRYPTO_DEFAULT,
            None,
        ),
        (
            undeclared,
            b3,
            None,
            "mini index regions",
            CRYPTO_DEFAULT,
            None,
        ),
    ] {
        let at = format!("{feed}/{symbol} wearing {worn:?}");
        let names = offered(&config, feed, symbol, worn);
        assert_eq!(names.first().map(String::as_str), Some(first), "{at}");
        assert!(has(&names, shown), "{at}: {shown} is offered");
        match hidden {
            Some(hidden) => assert!(!has(&names, hidden), "{at}: {hidden} is another venue's"),
            None if worn.is_none() => assert_eq!(names.len(), all, "{at}: every look"),
            None => {}
        }
    }
}

/// A pick files the look alone: a width the trader only navigated to stays
/// on screen and never becomes the asset's saved one.
#[test]
fn a_pick_never_files_the_lane_navigation_shows() {
    let (config, presets) = (shipped(), bubble_presets::embedded());
    let store = AssetBubblesStore::default().shared();
    let open = || wearing(&store, &presets, &config, ("binance", "BTCUSDT"));
    let (mut look, mut screen) = open();
    let lane = |screen: &HeatmapConfig| (screen.live_lane.window, screen.live_lane.width_share);
    let (filed, setting) = (lane(&screen), look.lane_window_setting());
    let moved = (quantick_orderflow::LaneWindow::Fixed { ms: 6_000 }, 0.37);
    assert_ne!(moved.0, filed.0);
    (screen.live_lane.window, screen.live_lane.width_share) = moved;
    assert!(look.apply_preset("mini index regions", &mut screen));
    look.sync(&screen, false, false);
    assert_eq!(lane(&screen), moved, "kept on screen");
    assert_eq!(look.lane_window_setting(), setting);
    let (reopened, saved) = open();
    assert_eq!(
        reopened.look_name(),
        "mini index regions",
        "the look is filed"
    );
    assert_eq!(lane(&saved), filed, "the navigated lane is not");
}
