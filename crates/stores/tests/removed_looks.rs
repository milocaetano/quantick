//! A file saved while the removed bubble looks and drawings existed: what each
//! asset and each of the trader's own looks opens as, once, with the file from
//! before kept beside it.
//!
//! Every call that logs runs under [`logged`]: a thread with no subscriber that
//! is first to reach a line can cache it as unwanted for the whole process.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use quantick_orderflow::config::theme::PaletteChoice;
use quantick_orderflow::{HeatModel, HeatmapConfig, LaneWindow, LiveLaneStyle, TickBubbleStyle};
use quantick_stores::bubble_asset_store::{AssetBinding, AssetBubblesStore, SharedAssetBubbles};
use quantick_stores::bubble_assets::{self, AssetBubbles, AssetBubblesFile, AssetSource};
use quantick_stores::bubble_look::BubbleLook;
use quantick_stores::bubble_presets::{self, BubblePreset, BubblePresetFile, PresetSource};
use quantick_stores::config::{
    AppConfig, ConfigSource, EMBEDDED_DEFAULT, load_with_private_section, parse_config_source,
};
use quantick_stores::plugins::PluginRegistry;

mod scratch {
    quantick_test_support::scratch!();
}

const CRYPTO: &str = "Crypto default";
const REGIONS: &str = "mini index regions";
const SAVED: &str = include_str!("fixtures/bubble-assets-removed-looks.toml");
const PRESETS: &str = include_str!("fixtures/bubbles-removed-looks.toml");
const OLDER: &str = include_str!("fixtures/bubbles-older-presets.toml");
const REMOVED: [&str; 9] = [
    "default",
    "Binance BTC Spot spheres",
    "Binance BTC perpetual spheres",
    "mini index sweeps",
    "dense tape",
    "dense tape btc",
    "3d spheres",
    "consumption focus",
    "live lane pie",
];

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What `run` returns, and the lines it logged.
fn logged<T>(run: impl FnOnce() -> T) -> (T, String) {
    let log = Capture::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .finish();
    let value = tracing::subscriber::with_default(subscriber, run);
    let lines = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    (value, lines)
}

/// `text` as a launch of the shipped download loads it: its plugins installed.
fn config(text: &str) -> AppConfig {
    let additions = Path::new("no-added-symbols.toml");
    let mut config = parse_config_source(text, &ConfigSource::Embedded, additions).unwrap();
    let folders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    config.register_installed_plugins(&PluginRegistry::discover(&folders));
    config
}

fn backup_of(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap().to_str().unwrap();
    path.with_file_name(format!("{name}.before-removed-looks"))
}

/// Open the store at `path` as a launch does and save what it moved: the
/// write's outcome, the file afterwards and the lines logged.
fn launch(path: &Path) -> (Option<bool>, AssetBubblesFile, String) {
    let (written, lines) = logged(|| {
        let mut store = AssetBubblesStore::load(path.to_owned());
        store.migrate_identities(&config(EMBEDDED_DEFAULT));
        store.flush().map(|outcome| outcome.is_ok())
    });
    let after = bubble_assets::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    (written, after, lines)
}

fn shipped(name: &str) -> BubblePreset {
    bubble_presets::embedded().get(name).unwrap().clone()
}

/// `mine` drawn as `kept` draws its lane: what a moved look's lane is.
fn lane_on(mine: &LiveLaneStyle, kept: &LiveLaneStyle) -> LiveLaneStyle {
    LiveLaneStyle {
        native_tape: kept.native_tape,
        stable_size: kept.stable_size,
        forward_book_preview: kept.forward_book_preview,
        radius_scale: kept.radius_scale,
        cluster_ms: kept.cluster_ms,
        ..mine.clone()
    }
}

/// The saved lane, but for how it draws.
fn lane(settings: &AssetBubbles) -> LiveLaneStyle {
    lane_on(&settings.look.live_lane, &LiveLaneStyle::default())
}

/// What of `settings` is the trader's whatever the look.
fn own(settings: &AssetBubbles) -> impl PartialEq + std::fmt::Debug {
    let look = &settings.look;
    (
        (settings.bubbles, settings.candle_aggression),
        (settings.flow_ignore_opening, settings.fold_market_closed),
        (lane(settings), look.palette, settings.heat_colours),
        (look.bubbles.buy_color, look.bubbles.sell_color),
        look.bubbles.label_color,
        look.volume_dot_ignore_opening_burst_in_scale,
    )
}

/// The saved tick spheres, as far as an unchanged choice reads.
fn spheres(style: Option<TickBubbleStyle>) -> Option<(f64, f32, f32, f32, bool)> {
    style.map(|style| {
        (
            style.reference_quantity,
            style.max_radius,
            style.label_min_radius,
            style.opacity,
            style.zoom_regions,
        )
    })
}

/// The Trail an asset moved from `old` to `kept` wears: its own, else the kept
/// look's where the shipped config switches the asset's mode on, as a fresh
/// one opens. A file never says whether an absent Trail was picked.
fn trail(key: &str, old: &BubblePreset, kept: &BubblePreset) -> Option<TickBubbleStyle> {
    let moded = !["hyperliquid:GONE", "WDO$N", "XAUUSD", "VALE3", "US500"].contains(&key);
    old.tick_bubbles
        .or_else(|| kept.tick_bubbles.filter(|_| moded))
}

/// Every removed name moves to the look of its venue, and only the look
/// changes: the trader's settings stay, his own tick spheres with them.
#[test]
fn each_removed_look_gives_way_to_its_venues_and_keeps_what_is_the_traders() {
    let dir = scratch::ScratchDir::new("removed-looks");
    let path = dir.path().join("bubble-assets.toml");
    std::fs::write(&path, SAVED).unwrap();
    let before = bubble_assets::parse(SAVED).unwrap();
    let (written, after, lines) = launch(&path);
    assert_eq!(written, Some(true));
    assert_eq!(after.version, before.version);
    assert_eq!(after.save_changes_off, before.save_changes_off);
    let moves = [
        ("BTCUSDT", "Binance BTC Spot spheres", CRYPTO),
        (
            "binance-futures:BTCUSDT.p",
            "Binance BTC perpetual spheres",
            CRYPTO,
        ),
        ("binance:ETHUSDT", "3d spheres", CRYPTO),
        ("hyperliquid:BTC", "dense tape btc", CRYPTO),
        ("hyperliquid:ETH", "dense tape", CRYPTO),
        // Nothing offers it now; the key still names its venue.
        ("hyperliquid:GONE", "live lane pie", CRYPTO),
        ("WIN*", "mini index sweeps", REGIONS),
        ("WDO$N", "live lane pie", REGIONS),
        ("XAUUSD", "consumption focus", REGIONS),
        // No feed knows it: the shipped opening look.
        ("VALE3", "default", REGIONS),
    ];
    for (key, from, to) in moves {
        let (old, new) = (before.get(key).unwrap(), after.get(key).unwrap());
        assert_eq!(old.look.name, from, "{key}");
        assert_eq!(new.look.name, to, "{key}");
        assert_eq!(own(new), own(old), "{key}");
        let kept = shipped(to);
        assert_eq!(new.look.tick_bubbles, trail(key, &old.look, &kept), "{key}");
        // The trader's own bubble size, or the kept look's where none was saved.
        let scale = if key == "BTCUSDT" {
            old.look.bubbles.display_scale
        } else {
            kept.bubbles.display_scale
        };
        assert_eq!(new.look.bubbles.display_scale, scale, "{key}");
        assert_eq!(new.look.cluster_ms, kept.cluster_ms, "{key}");
        assert_eq!(new.look.overlap_merge, kept.overlap_merge, "{key}");
        let drawn = lane_on(&old.look.live_lane, &kept.live_lane);
        assert_eq!(new.look.live_lane, drawn, "{key}");
        assert_eq!(new.look.bubbles.max_radius, kept.bubbles.max_radius);
        let line = lines
            .lines()
            .filter(|line| line.contains(&format!("asset=\"{key}\"")));
        let line: Vec<_> = line.collect();
        assert_eq!(line.len(), 1, "{key}: {lines}");
        assert!(line[0].contains(from) && line[0].contains(to), "{line:?}");
    }
    let size = after.get("BTCUSDT").unwrap().look.bubbles.display_scale;
    assert_eq!((size.tape, size.candle), (1.9, 0.8));
    let named: Vec<_> = moves.iter().map(|(_, from, _)| *from).collect();
    assert!(REMOVED.iter().all(|name| named.contains(name)));
    // The removed look's own consumption colour is not taken for the trader's.
    assert_eq!(after.get("XAUUSD").unwrap().look.bubbles.front_color, None);
    assert_eq!(
        after.get("WDO$N").unwrap().look.bubbles.front_color,
        Some([1, 2, 3])
    );
    // The full dot size of the perpetual look was the market's scale.
    let full = |key: &str| after.get(key).unwrap().look.volume_dot_full_quantity;
    assert_eq!(full("binance-futures:BTCUSDT.p"), 10.0);
    assert_eq!(full("BTCUSDT"), 1.0);
    // An asset that had no spheres of its own wears the kept look's.
    let worn = |key: &str| after.get(key).unwrap().look.tick_bubbles;
    assert!(worn("hyperliquid:BTC").is_some());
    assert_eq!(
        worn("hyperliquid:BTC"),
        shipped(CRYPTO).tick_bubbles,
        "a dense tape asset"
    );
    assert_eq!(worn("WDO$N"), None, "no asset mode, no spheres");
}

/// An asset moved off a removed look still keeps its Trail, window, width and
/// heat model, on the kept look it opens on and over the next look picked.
#[test]
fn a_look_pick_after_the_move_changes_only_the_look() {
    let dir = scratch::ScratchDir::new("moved-then-picked");
    let path = dir.path().join("bubble-assets.toml");
    let detailed = "[assets.\"BTCUSDT\".look.live_lane]\n";
    for smoothed in [false, true] {
        let heat = format!("{detailed}depth_time_averaging = {smoothed}\ntape_only = true\n");
        let text = SAVED.replacen(detailed, &heat, 1);
        assert_ne!(text, SAVED);
        std::fs::write(&path, &text).unwrap();
        let saved = bubble_assets::parse(&text).unwrap();
        let saved = &saved.get("BTCUSDT").unwrap().look;
        let model = if smoothed {
            HeatModel::Smoothed
        } else {
            HeatModel::Detailed
        };
        let kept = |config: &HeatmapConfig, at: &str| {
            let lane = &config.live_lane;
            assert_eq!(config.heat_model(), model, "{at}");
            assert!(lane.tape_only, "{at}");
            assert_eq!(lane.window, saved.live_lane.window, "{at}");
            assert_eq!(lane.width_share, saved.live_lane.width_share, "{at}");
            let trail = config.volume_dots.tick_bubbles;
            assert_eq!(spheres(trail), spheres(saved.tick_bubbles), "{at}");
        };
        logged(|| {
            let shipped = config(EMBEDDED_DEFAULT);
            let mut store = AssetBubblesStore::load(path.clone());
            store.migrate_identities(&shipped);
            let presets = bubble_presets::embedded();
            let market = ("binance", "BTCUSDT");
            let (binding, settings) =
                AssetBinding::bind(store.shared(), &shipped, market, &presets, false);
            let mut screen = HeatmapConfig::default();
            let loaded = (presets, PresetSource::Embedded, None);
            let mut look = BubbleLook::open(loaded, &mut screen);
            look.bind(binding);
            look.wear(&settings, false, &mut screen);
            assert_eq!(look.look_name(), CRYPTO);
            kept(&screen, "moved");
            for name in [REGIONS, CRYPTO] {
                assert!(look.apply_preset(name, &mut screen), "{name}");
                assert_eq!(look.look_name(), name);
                kept(&screen, name);
            }
        });
    }
}

/// A saved bubble size stays as saved, 1.0 included, and only an asset with
/// none takes the kept look's: on a removed look and on one the trader made.
#[test]
fn a_saved_bubble_size_stays_and_only_a_missing_one_is_the_kept_looks() {
    let kept = shipped(CRYPTO).bubbles.display_scale;
    assert!(!kept.is_identity(), "or absent and 1.0 would read alike");
    for (key, header) in [
        ("BTCUSDT", "[assets.\"BTCUSDT\".look.bubbles]\n"),
        (
            "hyperliquid:SOL",
            "[assets.\"hyperliquid:SOL\".look.bubbles]\n",
        ),
    ] {
        for (saved, size) in [
            ("{ tape = 1.0, candle = 0.25 }", (1.0, 0.25)),
            ("{ tape = 1.0, candle = 1.0 }", (1.0, 1.0)),
            // A side left out of a saved size reads as 1.0, as it always did.
            ("{ candle = 0.25 }", (1.0, 0.25)),
            ("{ tape = 1.0 }", (1.0, 1.0)),
            ("", (kept.tape, kept.candle)),
        ] {
            let none = SAVED.replace("display_scale = { tape = 1.9, candle = 0.8 }\n", "");
            let line = format!("{header}display_scale = {saved}\n");
            let text = if saved.is_empty() {
                none
            } else {
                none.replacen(header, &line, 1)
            };
            let dir = scratch::ScratchDir::new("saved-size");
            let path = dir.path().join("bubble-assets.toml");
            std::fs::write(&path, text).unwrap();
            let (written, after, _) = launch(&path);
            assert_eq!(written, Some(true));
            let look = &after.get(key).unwrap().look;
            assert_eq!(look.name, CRYPTO);
            let new = look.bubbles.display_scale;
            assert_eq!((new.tape, new.candle), size, "{key}: '{saved}'");
        }
    }
}

/// The palette and the Tape's window and view stay exactly as saved, whichever
/// of its two forms the palette was saved in.
#[test]
fn a_saved_palette_window_and_tape_view_stay() {
    let snapshot =
        PaletteChoice::Snapshot(quantick_appearance::ResolvedTheme::bundled_dark().orderflow);
    let historical = PaletteChoice::legacy();
    for name in REMOVED {
        for palette in [historical, snapshot] {
            let mut file = bubble_assets::parse(SAVED).unwrap();
            let look = &mut file.assets.get_mut("BTCUSDT").unwrap().look;
            look.name = name.to_owned();
            look.palette = palette;
            look.live_lane.window = LaneWindow::Fixed { ms: 300_000 };
            look.live_lane.tape_only = true;
            let text = bubble_assets::render(&file).unwrap();
            assert!(text.contains("window_ms = 300000") && text.contains("tape_only = true"));
            let form = if palette == historical {
                "value = \"bookmap\""
            } else {
                "source = \"snapshot\""
            };
            assert!(text.contains(form), "{text}");
            let dir = scratch::ScratchDir::new("saved-palette");
            let path = dir.path().join("bubble-assets.toml");
            std::fs::write(&path, text).unwrap();
            let (_, after, _) = launch(&path);
            let look = &after.get("BTCUSDT").unwrap().look;
            assert_eq!(look.name, CRYPTO);
            assert_eq!(look.palette, palette, "{name}");
            // And through the next launch, colours and all.
            let again = AssetBubblesStore::load(path.clone());
            let read = again.get("BTCUSDT").unwrap().look.palette;
            assert_eq!(read, palette, "{name}");
            let theme = quantick_appearance::ResolvedTheme::bundled_dark().orderflow;
            assert_eq!(read.resolve(&theme), palette.resolve(&theme), "{name}");
            assert_eq!(look.live_lane.window, LaneWindow::Fixed { ms: 300_000 });
            assert!(look.live_lane.tape_only, "{name}");
        }
    }
}

/// Of a moved asset's lane the trader's choices stay and the drawing is the
/// kept look's, on every removed look and on one the trader made, with each
/// field saved unlike both looks' own.
#[test]
fn a_moved_lane_keeps_the_choices_and_draws_like_the_kept_look() {
    for (key, to) in [
        ("BTCUSDT", CRYPTO),
        ("WIN*", REGIONS),
        ("hyperliquid:SOL", CRYPTO),
        ("US500", REGIONS),
    ] {
        let kept = shipped(to).live_lane;
        let saved = LiveLaneStyle {
            width_share: 0.61,
            window: LaneWindow::Auto { zoom: 2.5 },
            cluster_ms: Some(137),
            radius_scale: 1.7,
            show_marks: !kept.show_marks,
            enabled: !kept.enabled,
            show_depth: !kept.show_depth,
            show_aggressions: !kept.show_aggressions,
            native_tape: !kept.native_tape,
            depth_time_averaging: !kept.depth_time_averaging,
            forward_book_preview: !kept.forward_book_preview,
            bbo_lines: !kept.bbo_lines,
            stable_size: !kept.stable_size,
            tape_only: !kept.tape_only,
            fold_market_closed: !kept.fold_market_closed,
            ..kept.clone()
        };
        let mine = ["US500", "hyperliquid:SOL"].contains(&key);
        for name in if mine { &["my own"][..] } else { &REMOVED[..] } {
            let mut text: toml::Table = SAVED.parse().unwrap();
            let look = &mut text["assets"][key]["look"];
            look["name"] = toml::Value::from(*name);
            look["live_lane"] = toml::Value::try_from(&saved).unwrap();
            let dir = scratch::ScratchDir::new("moved-lane");
            let path = dir.path().join("bubble-assets.toml");
            std::fs::write(&path, toml::to_string(&text).unwrap()).unwrap();
            let (written, after, _) = launch(&path);
            assert_eq!(written, Some(true));
            let look = &after.get(key).unwrap().look;
            assert_eq!(look.name, to, "{key}: {name}");
            assert_eq!(look.live_lane, lane_on(&saved, &kept), "{key}: {name}");
        }
    }
}

/// Peak spheres load as off, with no line about them.
#[test]
fn saved_peak_spheres_load_as_off_in_silence() {
    let dir = scratch::ScratchDir::new("peaks-off");
    let path = dir.path().join("bubble-assets.toml");
    let text = format!(
        "version = 1\n[assets.\"WIN*\"]\n[assets.\"WIN*\".look]\nname = \"{REGIONS}\"\n\
         [assets.\"WIN*\".look.tick_bubbles]\nreference_quantity = 1.0\n\
         reference_mode = \"visible_max\"\nzoom_regions = true\npeak_spheres = true\n\
         max_radius = 21.0\nlabel_min_radius = 8.0\nopacity = 0.9\n"
    );
    std::fs::write(&path, &text).unwrap();
    let (written, after, lines) = launch(&path);
    assert_eq!(written, None, "nothing to move");
    let tick = after.get("WIN*").unwrap().look.tick_bubbles.unwrap();
    assert_eq!(tick.max_radius, 21.0);
    assert!(!toml::to_string(&tick).unwrap().contains("peak_spheres"));
    assert!(!lines.contains("ASSET_BUBBLES_LOOK_REPLACED"), "{lines}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}

/// A look the trader saved that asks for nothing removed stays exactly as it
/// is, under its own name; one that asks for a removed drawing gives way to
/// the venue's look with the trader's window, sizes, layers, colours and
/// tick spheres.
#[test]
fn a_made_look_stays_unless_it_asks_for_a_removed_drawing() {
    let dir = scratch::ScratchDir::new("made-looks");
    let path = dir.path().join("bubble-assets.toml");
    std::fs::write(&path, SAVED).unwrap();
    let before = bubble_assets::parse(SAVED).unwrap();
    let (_, after, lines) = launch(&path);
    // Started from a removed preset, saved under a name of its own.
    assert_eq!(after.get("ETHUSDT"), before.get("ETHUSDT"));
    assert!(!lines.contains("asset=\"ETHUSDT\""), "{lines}");
    for (key, to, asked) in [
        ("hyperliquid:SOL", CRYPTO, "consumption_mark"),
        ("hyperliquid:HYPE", CRYPTO, "hollow_small_buys"),
        ("hyperliquid:ZEC", CRYPTO, "trail_length"),
        ("US500", REGIONS, "show_impact_ring"),
        ("hyperliquid:XRP", CRYPTO, "tick_bubbles.reference_mode"),
    ] {
        let (old, new) = (before.get(key).unwrap(), after.get(key).unwrap());
        assert_eq!(new.look.name, to, "{key}");
        assert_eq!(own(new), own(old), "{key}");
        let sizes = |look: &BubblePreset| {
            let bubbles = &look.bubbles;
            (
                (bubbles.min_radius, bubbles.max_radius),
                (bubbles.label_min_radius, bubbles.front_color),
                look.palette,
            )
        };
        assert_eq!(sizes(&new.look), sizes(&old.look), "{key}");
        let drawn = lane_on(&old.look.live_lane, &shipped(to).live_lane);
        assert_eq!(new.look.live_lane, drawn, "{key}");
        // None was saved, so the size is the kept look's.
        assert_eq!(
            new.look.bubbles.display_scale,
            shipped(to).bubbles.display_scale,
            "{key}"
        );
        assert_eq!(
            new.look.tick_bubbles,
            trail(key, &old.look, &shipped(to)),
            "{key}"
        );
        let line = lines
            .lines()
            .find(|line| line.contains(&format!("asset=\"{key}\"")));
        assert!(
            line.is_some_and(|line| line.contains(asked)),
            "{key}: {lines}"
        );
    }
    let sol = &after.get("hyperliquid:SOL").unwrap().look;
    assert_eq!(sol.live_lane.window, LaneWindow::Fixed { ms: 45_000 });
}

/// A second launch finds nothing to move, and the file reads on.
#[test]
fn moving_twice_changes_nothing() {
    let dir = scratch::ScratchDir::new("removed-twice");
    let path = dir.path().join("bubble-assets.toml");
    std::fs::write(&path, SAVED).unwrap();
    launch(&path);
    let once = std::fs::read_to_string(&path).unwrap();
    assert_ne!(once, SAVED);
    let (written, _, lines) = launch(&path);
    assert_eq!(written, None, "{lines}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), once);
}

/// The file from before the first save over it is kept, byte for byte, and
/// never written over by a later one.
#[test]
fn the_file_from_before_the_move_is_kept_once() {
    let dir = scratch::ScratchDir::new("removed-backup");
    let path = dir.path().join("bubble-assets.toml");
    std::fs::write(&path, SAVED).unwrap();
    launch(&path);
    assert_eq!(std::fs::read_to_string(backup_of(&path)).unwrap(), SAVED);
    // An old file put back moves again; the first copy stays.
    let second = SAVED.replace("width_share = 0.35", "width_share = 0.45");
    assert_ne!(second, SAVED);
    std::fs::write(&path, &second).unwrap();
    let (written, _, _) = launch(&path);
    assert_eq!(written, Some(true));
    assert_eq!(std::fs::read_to_string(backup_of(&path)).unwrap(), SAVED);
}

/// With no copy possible the file is left exactly as it is, the moved settings
/// stay in memory, and a line says so.
#[test]
fn a_file_that_cannot_be_copied_is_not_written_over() {
    let dir = scratch::ScratchDir::new("removed-no-backup");
    let path = dir.path().join("bubble-assets.toml");
    std::fs::write(&path, SAVED).unwrap();
    std::fs::create_dir(backup_of(&path)).unwrap();
    let ((), lines) = logged(|| {
        let mut store = AssetBubblesStore::load(path.clone());
        store.migrate_identities(&config(EMBEDDED_DEFAULT));
        assert!(matches!(store.flush(), Some(Err(_))));
        assert_eq!(store.get("WIN*").unwrap().look.name, REGIONS);
        assert!(store.unsaved("WIN*").is_some());
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), SAVED);
    assert!(
        lines.contains("BUBBLE_ASSETS_NOT_SAVED") && lines.contains("before-removed-looks"),
        "{lines}"
    );
}

/// The presets file: removed looks are not offered, a look of the trader's own
/// stays, and one asking for a removed drawing keeps its name and values. The
/// file from before the first save over it is kept.
#[test]
fn a_presets_file_keeps_the_traders_looks_and_a_copy_of_itself() {
    let dir = scratch::ScratchDir::new("removed-presets");
    let path = dir.path().join("bubbles.toml");
    std::fs::write(&path, PRESETS).unwrap();
    let ((read, ..), lines) = logged(|| bubble_presets::load_from(Some(path.clone())));
    assert!(REMOVED.iter().all(|name| read.get(name).is_none()));
    let plain = read.get("my calm look").unwrap();
    assert_eq!(plain.cluster_ms, 750);
    assert_eq!(plain.bubbles.max_radius, 22.0);
    let marked = read.get("my trails").unwrap();
    let opening = bubble_presets::opening_look();
    assert_eq!(marked.cluster_ms, opening.cluster_ms);
    assert_eq!(marked.bubbles.max_radius, 19.0);
    assert_eq!(marked.bubbles.buy_color, Some([10, 20, 30]));
    assert_eq!(marked.live_lane.window, LaneWindow::Fixed { ms: 45_000 });
    let line = lines.lines().find(|line| line.contains("my trails"));
    assert!(
        line.is_some_and(|line| line.contains("trail_length")),
        "{lines}"
    );
    assert!(!lines.contains("my calm look"), "{lines}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), PRESETS);

    let ((), _) = logged(|| {
        bubble_presets::save_to(path.clone(), &read).unwrap();
        bubble_presets::save_to(path.clone(), &read).unwrap();
    });
    assert_eq!(std::fs::read_to_string(backup_of(&path)).unwrap(), PRESETS);
    let ((again, ..), _) = logged(|| bubble_presets::load_from(Some(path.clone())));
    assert_eq!(again, read);

    // No copy, no save.
    std::fs::write(&path, PRESETS).unwrap();
    std::fs::remove_file(backup_of(&path)).unwrap();
    std::fs::create_dir(backup_of(&path)).unwrap();
    let (saved, _) = logged(|| bubble_presets::save_to(path.clone(), &read));
    assert!(saved.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), PRESETS);
}

/// A user's feed config naming a removed look opens on the venue's kept one
/// and says so; "default" reads the active look, as it did.
#[test]
fn a_feed_config_naming_a_removed_look_opens_on_its_venues() {
    for name in &REMOVED[1..] {
        let text = EMBEDDED_DEFAULT
            .replace(
                &format!("\"BTCUSDT\" = \"{CRYPTO}\""),
                &format!("\"BTCUSDT\" = \"{name}\""),
            )
            .replace(
                &format!("\"WIN*\" = \"{REGIONS}\""),
                &format!("\"WIN*\" = \"{name}\""),
            )
            .replace(
                &format!("\nbubble_preset = \"{REGIONS}\""),
                &format!("\nbubble_preset = \"{name}\""),
            );
        assert_eq!(text.matches(name).count(), 4, "every venue names it");
        let (config, lines) = logged(|| config(&text));
        let preset = |feed: &str, symbol: &str| config.bubble_asset(feed, symbol).preset;
        assert_eq!(
            preset("binance", "BTCUSDT").as_deref(),
            Some(CRYPTO),
            "{name}"
        );
        assert_eq!(preset("metatrader-b3", "WINV26").as_deref(), Some(REGIONS));
        assert_eq!(preset("metatrader-b3", "WDO$N").as_deref(), Some(REGIONS));
        assert_eq!(
            preset("metatrader-tickmill", "XAUUSD").as_deref(),
            Some(REGIONS)
        );
        assert!(
            lines.contains("FEED_BUBBLE_PRESET_REPLACED") && lines.contains(name),
            "{lines}"
        );
    }
}

/// A trader's own config file naming a removed look, for a whole feed and for
/// one symbol, loads as a launch loads it: each opens on its venue's look with
/// nothing on screen and one line in the log, the file is left as it is, and a
/// name that never existed still warns.
#[test]
fn a_users_config_file_naming_a_removed_look_opens_without_a_warning() {
    let text = EMBEDDED_DEFAULT
        .replace(
            &format!("\nbubble_preset = \"{REGIONS}\""),
            "\nbubble_preset = \"live lane pie\"",
        )
        .replace(
            &format!("\"BTCUSDT\" = \"{CRYPTO}\""),
            "\"BTCUSDT\" = \"live lane pie\"",
        )
        .replace(
            &format!("\"WIN*\" = \"{REGIONS}\""),
            "\"WIN*\" = \"never a look\"",
        );
    assert_eq!(text.matches("\"live lane pie\"").count(), 3);
    assert_eq!(text.matches("\"never a look\"").count(), 1);
    let dir = scratch::ScratchDir::new("user-config");
    let path = dir.path().join("my-feeds.toml");
    std::fs::write(&path, &text).unwrap();
    let ((config, source, ()), lines) = logged(|| {
        let added = dir.path().join("no-added-symbols.toml");
        let admit = |_: toml::Table| Ok(());
        let mut loaded = load_with_private_section(Some(&path), &added, "private", admit).unwrap();
        let folders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        (loaded.0).register_installed_plugins(&PluginRegistry::discover(&folders));
        loaded
    });
    assert_eq!(source, ConfigSource::EnvPath(path.clone()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert_eq!(lines.lines().count(), 1, "{lines}");
    assert!(lines.contains(" INFO ") && lines.contains("live lane pie"));
    assert!(lines.contains("FEED_BUBBLE_PRESET_REPLACED"), "{lines}");
    for (feed, symbol, look, known) in [
        ("binance", "BTCUSDT", CRYPTO, true),
        ("metatrader-b3", "WDO$N", REGIONS, true),
        ("metatrader-b3", "WDOX26", REGIONS, true),
        ("metatrader-tickmill", "XAUUSD", REGIONS, true),
        ("metatrader-b3", "WINV26", REGIONS, false),
    ] {
        let ((name, status, source), lines) = logged(|| {
            let presets = bubble_presets::embedded();
            let store = AssetBubblesStore::default().shared();
            let (binding, settings) =
                AssetBinding::bind(store, &config, (feed, symbol), &presets, false);
            let source = binding.source();
            let mut screen = HeatmapConfig::default();
            let loaded = (presets, PresetSource::Embedded, None);
            let mut worn = BubbleLook::open(loaded, &mut screen);
            worn.bind(binding);
            worn.wear(&settings, false, &mut screen);
            let status = worn.status().map(str::to_owned);
            (worn.look_name().to_owned(), status, source)
        });
        assert_eq!((name.as_str(), status), (look, None), "{symbol}");
        assert_eq!(source == AssetSource::Declared, known, "{symbol}");
        let warned = lines.contains("FEED_BUBBLE_PRESET_UNKNOWN");
        assert_eq!(warned, !known, "{symbol}: {lines}");
        assert_eq!(lines.contains(" WARN "), !known, "{symbol}: {lines}");
    }
}

/// A feed config moved off a removed look names the kept one, which a presets
/// file from before that look lacks: the asset opens on the shipped look of
/// that name, never on whatever the file opens on.
#[test]
fn a_moved_config_opens_on_the_shipped_look_a_presets_file_lacks() {
    let text = EMBEDDED_DEFAULT.replace(
        &format!("\"BTCUSDT\" = \"{CRYPTO}\""),
        "\"BTCUSDT\" = \"Binance BTC Spot spheres\"",
    );
    let mut presets = bubble_presets::embedded();
    assert!(presets.remove(CRYPTO));
    assert_eq!(presets.active, REGIONS);
    let ((binding, settings), lines) = logged(|| {
        let store = AssetBubblesStore::default().shared();
        let market = ("binance", "BTCUSDT");
        AssetBinding::bind(store, &config(&text), market, &presets, false)
    });
    assert_eq!(settings.look.name, CRYPTO);
    assert_eq!(settings.look.bubbles, shipped(CRYPTO).bubbles);
    assert_eq!(binding.source(), AssetSource::Declared);
    assert_eq!(binding.factory_look(&presets), settings.look);
    assert!(!lines.contains("FEED_BUBBLE_PRESET_UNKNOWN"), "{lines}");
}

/// The older presets file in `dir`, as a launch meets it.
fn older_file(dir: &scratch::ScratchDir) -> PathBuf {
    let path = dir.path().join("bubbles.toml");
    std::fs::write(&path, OLDER).unwrap();
    path
}

/// A view on `market` as a tab opens it: `path` read, the asset bound to
/// `store` and its settings on screen.
fn view(
    path: &Path,
    store: &SharedAssetBubbles,
    market: (&str, &str),
) -> (BubbleLook, HeatmapConfig) {
    let mut screen = HeatmapConfig::default();
    let loaded = bubble_presets::load_from(Some(path.to_owned()));
    let mut look = BubbleLook::open(loaded, &mut screen);
    let shipped = config(EMBEDDED_DEFAULT);
    let (binding, settings) =
        AssetBinding::bind(store.clone(), &shipped, market, look.presets(), false);
    look.bind(binding);
    look.wear(&settings, false, &mut screen);
    (look, screen)
}

fn offered(look: &BubbleLook) -> Vec<&str> {
    let looks = look.offered_looks();
    looks.into_iter().map(|look| look.name.as_str()).collect()
}

/// The preset tables of a presets file's text whose name was removed.
fn removed_entries(text: &str) -> Vec<toml::Value> {
    let document: toml::Table = text.parse().unwrap();
    let presets = document["presets"].as_array().unwrap().iter();
    let removed = |preset: &&toml::Value| REMOVED.contains(&preset["name"].as_str().unwrap());
    presets.filter(removed).cloned().collect()
}

/// A presets file from before a look shipped hides none that ships: each asset
/// opens on its venue's, the picker lists it and a call may name it. The file
/// overrides the look it holds, and reading it writes nothing.
#[test]
fn an_older_presets_file_hides_no_shipped_look() {
    let dir = scratch::ScratchDir::new("older-presets");
    let path = older_file(&dir);
    let store = AssetBubblesStore::default().shared();
    logged(|| {
        for (market, opens) in [
            (("binance", "BTCUSDT"), CRYPTO),
            (("metatrader-b3", "WINV26"), REGIONS),
        ] {
            let (mut look, mut screen) = view(&path, &store, market);
            assert_eq!(look.look_name(), opens, "{market:?}");
            assert_eq!(look.status(), None, "{market:?}");
            assert_eq!(offered(&look), [opens], "{market:?}");
            assert_eq!(look.preset_page(0, 64).unwrap(), [REGIONS, CRYPTO]);
            assert_eq!(look.preset_page(1, 64).unwrap(), [CRYPTO]);
            for name in [CRYPTO, REGIONS] {
                look.apply_named_preset(name, &mut screen).unwrap();
                assert_eq!(look.look_name(), name, "{market:?}");
            }
            assert_eq!(screen.bubble_cluster_ms, 333, "the file's own version");
        }
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), OLDER);
    assert!(!backup_of(&path).exists());
}

/// What reading the older file skips is said in one line of the log, however
/// many looks it holds, and the skipped looks warn of nothing.
#[test]
fn an_older_presets_file_logs_one_line_a_load() {
    let dir = scratch::ScratchDir::new("older-presets-log");
    let path = older_file(&dir);
    let ((_, source, error), lines) = logged(|| bubble_presets::load_from(Some(path.clone())));
    assert_eq!((source, error), (PresetSource::EnvPath(path), None));
    assert_eq!(lines.lines().count(), 1, "{lines}");
    assert!(lines.contains(" INFO ") && lines.contains("BUBBLE_PRESET_RETIRED"));
    assert!(REMOVED.iter().all(|name| lines.contains(name)), "{lines}");
}

/// An asset saved on a look the older file lacks, or on a removed one, opens
/// with its own settings on a look the picker lists and a pick finds again.
#[test]
fn a_saved_asset_finds_its_look_beside_an_older_presets_file() {
    let dir = scratch::ScratchDir::new("older-presets-assets");
    let path = older_file(&dir);
    let saved = SAVED.replacen("\"Binance BTC Spot spheres\"", &format!("\"{CRYPTO}\""), 1);
    assert_ne!(saved, SAVED);
    let assets = dir.path().join("bubble-assets.toml");
    std::fs::write(&assets, saved).unwrap();
    logged(|| {
        let mut store = AssetBubblesStore::load(assets.clone());
        store.migrate_identities(&config(EMBEDDED_DEFAULT));
        let kept = store.get("BTCUSDT").unwrap().look.clone();
        let store = store.shared();
        for market in [("binance", "BTCUSDT"), ("binance", "ETHUSDT")] {
            let (mut look, mut screen) = view(&path, &store, market);
            assert_eq!(look.look_name(), CRYPTO, "{market:?}");
            assert!(offered(&look).contains(&CRYPTO), "{market:?}");
            if market.1 == "BTCUSDT" {
                assert_eq!(screen.bubbles.display_scale, kept.bubbles.display_scale);
            }
            look.apply_named_preset(CRYPTO, &mut screen).unwrap();
        }
    });
}

/// A file opening on a removed look opens an asset no feed declares a look for
/// on its venue's, and resets it there; a view with no asset opens as shipped.
#[test]
fn a_file_opening_on_a_removed_look_opens_on_the_venues() {
    let dir = scratch::ScratchDir::new("older-presets-active");
    let path = dir.path().join("bubbles.toml");
    for name in REMOVED {
        std::fs::write(&path, format!("active = \"{name}\"\n")).unwrap();
        logged(|| {
            let store = AssetBubblesStore::default().shared();
            for (feed, venue) in [
                ("binance", CRYPTO),
                ("hyperliquid", CRYPTO),
                ("metatrader-b3", REGIONS),
                ("no such feed", REGIONS),
            ] {
                let (mut look, mut screen) = view(&path, &store, (feed, "NOBODYS"));
                assert_eq!(look.look_name(), venue, "{name} on {feed}");
                assert!(!look.restore_factory(&mut screen), "{name} on {feed}");
            }
            let loaded = bubble_presets::load_from(Some(path.clone()));
            let unbound = BubbleLook::open(loaded, &mut HeatmapConfig::default());
            assert_eq!(unbound.look_name(), REGIONS, "{name}");
        });
    }
}

/// Saving and deleting a look in the panel keeps the removed looks and the
/// name the file opens on, value for value, writes no shipped look the trader
/// never saved, and leaves the one copy of the file as it was.
#[test]
fn a_panel_save_keeps_every_removed_look_in_the_file() {
    let dir = scratch::ScratchDir::new("older-presets-save");
    let path = older_file(&dir);
    let store = AssetBubblesStore::default().shared();
    let writer = |file: &BubblePresetFile| bubble_presets::save_to(path.clone(), file);
    let names = |text: &str| -> Vec<String> {
        let document: toml::Table = text.parse().unwrap();
        assert_eq!(document["active"].as_str(), Some("default"));
        let presets = document["presets"].as_array().unwrap().iter();
        let names = presets.map(|preset| preset["name"].as_str().unwrap().to_owned());
        names
            .filter(|name| !REMOVED.contains(&name.as_str()))
            .collect()
    };
    assert_eq!(removed_entries(OLDER).len(), REMOVED.len());
    logged(|| {
        let (mut look, screen) = view(&path, &store, ("binance", "BTCUSDT"));
        for (delete, own) in [(false, vec![REGIONS, "mine"]), (true, vec![REGIONS])] {
            "mine".clone_into(look.name_draft_mut());
            if delete {
                look.delete_preset(writer);
            } else {
                look.save_preset(&screen, writer);
            }
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(removed_entries(&text), removed_entries(OLDER), "{text}");
            assert_eq!(names(&text), own);
            assert_eq!(std::fs::read_to_string(backup_of(&path)).unwrap(), OLDER);
            let (read, ..) = bubble_presets::load_from(Some(path.clone()));
            assert_eq!(read.get(REGIONS).unwrap().cluster_ms, 333);
        }
    });
}

/// A file holding nothing but removed looks still reads after a save.
#[test]
fn a_file_of_removed_looks_alone_is_saved_and_read_back() {
    let dir = scratch::ScratchDir::new("older-presets-alone");
    let path = dir.path().join("bubbles.toml");
    std::fs::write(
        &path,
        "[[presets]]\nname = \"dense tape\"\ncluster_ms = 90\n",
    )
    .unwrap();
    logged(|| {
        let (read, ..) = bubble_presets::load_from(Some(path.clone()));
        bubble_presets::save_to(path.clone(), &read).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let entries = removed_entries(&text);
        assert_eq!(entries[0]["cluster_ms"].as_integer(), Some(90), "{text}");
        assert_eq!(bubble_presets::load_from(Some(path.clone())).2, None);
    });
}

/// A removed look is skipped whatever it holds: a value no look may have does
/// not hide the trader's own, and a save keeps it as it is. The same value in
/// any other look still refuses the file.
#[test]
fn a_removed_look_with_an_invalid_value_hides_nothing() {
    let dir = scratch::ScratchDir::new("older-presets-invalid");
    let path = dir.path().join("bubbles.toml");
    let text = |name: &str| {
        let bad = format!("[[presets]]\nname = \"{name}\"\ncluster_ms = \"fast\"\n");
        format!("active = \"mine\"\n\n{bad}\n[[presets]]\nname = \"mine\"\ncluster_ms = 750\n")
    };
    std::fs::write(&path, text(" dense tape ")).unwrap();
    logged(|| {
        for _ in 0..2 {
            let (read, source, error) = bubble_presets::load_from(Some(path.clone()));
            assert_eq!((source, error), (PresetSource::EnvPath(path.clone()), None));
            assert_eq!(read.active, "mine");
            assert_eq!(read.get("mine").unwrap().cluster_ms, 750);
            bubble_presets::save_to(path.clone(), &read).unwrap();
            let saved: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
            let kept = saved["presets"].as_array().unwrap().last().unwrap();
            assert_eq!(kept["name"].as_str(), Some(" dense tape "));
            assert_eq!(kept["cluster_ms"].as_str(), Some("fast"));
        }
        std::fs::write(&path, text("my tape")).unwrap();
        let (_, source, error) = bubble_presets::load_from(Some(path.clone()));
        assert_eq!(source, PresetSource::Embedded);
        assert!(error.unwrap().contains("cluster_ms"));
    });
}

/// A presets file that cannot be read is not an empty one: the panel's save is
/// refused and says so, and the file stays.
#[test]
fn a_save_over_a_file_that_cannot_be_read_is_refused() {
    let dir = scratch::ScratchDir::new("unreadable-presets");
    let path = older_file(&dir);
    let store = AssetBubblesStore::default().shared();
    logged(|| {
        let (mut look, screen) = view(&path, &store, ("binance", "BTCUSDT"));
        let unreadable = [OLDER.as_bytes(), b"# \xff\n"].concat();
        std::fs::write(&path, &unreadable).unwrap();
        "mine".clone_into(look.name_draft_mut());
        look.save_preset(&screen, |file| bubble_presets::save_to(path.clone(), file));
        let status = look.status().unwrap();
        assert!(status.starts_with("not saved"), "{status}");
        assert_eq!(std::fs::read(&path).unwrap(), unreadable);
        assert!(!backup_of(&path).exists());
    });
}

/// A file opening on a removed look opens undeclared assets on the looks of
/// their venues, so neither may be saved over or deleted from one asset.
#[test]
fn the_venue_looks_a_removed_active_opens_on_are_not_saved_over() {
    let mut undeclared = config(EMBEDDED_DEFAULT);
    for feed in &mut undeclared.feeds {
        feed.bubble_preset = None;
        feed.symbol_bubble_presets.clear();
    }
    logged(|| {
        let refused = |active: &str, name: &str| {
            let presets = BubblePresetFile {
                active: active.to_owned(),
                ..BubblePresetFile::default()
            };
            let store = AssetBubblesStore::default().shared();
            let market = ("binance", "BTCUSDT");
            let (binding, _) = AssetBinding::bind(store, &undeclared, market, &presets, false);
            binding.refuses_preset_name(name, &presets).is_some()
        };
        for name in [CRYPTO, REGIONS] {
            assert!(refused("dense tape", name), "{name}");
            assert_eq!(refused(REGIONS, name), name == REGIONS, "{name}");
        }
        assert!(!refused("dense tape", "mine"));
    });
}

/// Deleting the file's own version of the look it opens on, where the panel
/// allows it, opens the next view on the shipped one.
#[test]
fn a_deleted_override_leaves_a_file_that_opens_as_shipped() {
    let dir = scratch::ScratchDir::new("deleted-override");
    let path = dir.path().join("bubbles.toml");
    let text =
        format!("active = \"{REGIONS}\"\n[[presets]]\nname = \"{REGIONS}\"\ncluster_ms = 333\n");
    std::fs::write(&path, text).unwrap();
    logged(|| {
        // No asset bound: bound, the panel refuses the look others open on.
        let open = || {
            let mut screen = HeatmapConfig::default();
            let loaded = bubble_presets::load_from(Some(path.clone()));
            (
                BubbleLook::open(loaded, &mut screen),
                screen.bubble_cluster_ms,
            )
        };
        let (mut look, cluster_ms) = open();
        assert_eq!((look.look_name(), cluster_ms), (REGIONS, 333));
        look.delete_preset(|file| bubble_presets::save_to(path.clone(), file));
        let (look, cluster_ms) = open();
        assert_eq!(look.look_name(), REGIONS);
        assert_eq!(cluster_ms, shipped(REGIONS).cluster_ms);

        // Bound, with the shipped feeds, both kept looks are refused.
        let store = AssetBubblesStore::default().shared();
        for market in [("binance", "BTCUSDT"), ("metatrader-b3", "WINV26")] {
            let (mut look, _) = view(&path, &store, market);
            for name in [CRYPTO, REGIONS] {
                name.clone_into(look.name_draft_mut());
                look.delete_preset(|_| panic!("{name} reached the file"));
            }
        }
    });
}

/// With no presets file yet, the first save writes the trader's look alone.
#[test]
fn a_first_save_writes_no_shipped_look() {
    let dir = scratch::ScratchDir::new("first-presets-save");
    let path = dir.path().join("bubbles.toml");
    let store = AssetBubblesStore::default().shared();
    logged(|| {
        let (mut look, screen) = view(&path, &store, ("binance", "BTCUSDT"));
        assert!(!look.draft_is_stored(), "a shipped look is not the file's");
        "mine".clone_into(look.name_draft_mut());
        look.save_preset(&screen, |file| bubble_presets::save_to(path.clone(), file));
        assert_eq!(look.preset_page(0, 64).unwrap(), ["mine", REGIONS, CRYPTO]);
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("[[presets]]").count(), 1, "{text}");
}

/// A pick by any removed name, "default" among them, is refused as an unknown
/// one is and moves nothing: the trader's own bubble sizes stay.
#[test]
fn a_removed_name_picks_nothing() {
    let dir = scratch::ScratchDir::new("removed-pick");
    let store = AssetBubblesStore::default().shared();
    logged(|| {
        for path in [older_file(&dir), dir.path().join("no-such-file.toml")] {
            let (mut look, mut screen) = view(&path, &store, ("metatrader-b3", "WINV26"));
            screen.bubbles.display_scale.tape = 0.75;
            screen.bubbles.display_scale.candle = 1.35;
            let before = screen.clone();
            for name in REMOVED {
                let refused = look.apply_named_preset(name, &mut screen).unwrap_err();
                let refused = refused.to_string();
                assert!(refused.contains(&format!("'{name}'")), "{refused}");
                assert!(refused.contains("orderflow.bubbles.presets.list"));
                assert!(!look.apply_preset(name, &mut screen));
                assert_eq!((&screen, look.look_name()), (&before, REGIONS), "{name}");
            }
        }
    });
}

/// A presets file whose only removed thing is the name it opens on is copied
/// aside too, and a save leaves that name there.
#[test]
fn a_presets_file_that_only_opens_on_a_removed_look_is_copied_too() {
    for name in REMOVED {
        let dir = scratch::ScratchDir::new("removed-active");
        let path = dir.path().join("bubbles.toml");
        let text = format!("active = \"{name}\"\n\n[[presets]]\nname = \"mine\"\n");
        std::fs::write(&path, &text).unwrap();
        logged(|| {
            let (read, ..) = bubble_presets::load_from(Some(path.clone()));
            bubble_presets::save_to(path.clone(), &read).unwrap();
        });
        let saved: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(saved["active"].as_str(), Some(name));
        assert_eq!(std::fs::read_to_string(backup_of(&path)).unwrap(), text);
    }
}

/// The looks a feeds file names that the shipped presets file lacks.
fn unknown_looks(feeds: &str) -> Vec<String> {
    let presets = bubble_presets::embedded();
    let document: toml::Table = feeds.parse().unwrap();
    let mut unknown = Vec::new();
    for feed in document["feeds"].as_array().unwrap() {
        let whole = feed.get("bubble_preset").into_iter();
        let each = feed.get("symbol_bubble_presets");
        let each = each.and_then(toml::Value::as_table).into_iter().flatten();
        for name in whole.chain(each.map(|(_, name)| name)) {
            let name = name.as_str().unwrap();
            if presets.get(name).is_none() {
                unknown.push(name.to_owned());
            }
        }
    }
    unknown
}

/// Every look the shipped feeds name is one the shipped presets hold, read
/// from the text: loading moves a removed name to a kept one. The mini dollar
/// and the Tickmill symbols open on theirs with nothing to warn about.
#[test]
fn every_look_the_shipped_feeds_name_is_shipped() {
    assert_eq!(unknown_looks(EMBEDDED_DEFAULT), Vec::<String>::new());
    let old = format!("bubble_preset = \"{REGIONS}\"");
    let old = EMBEDDED_DEFAULT.replace(&old, "bubble_preset = \"live lane pie\"");
    assert_eq!(unknown_looks(&old), ["live lane pie"; 2], "or it sees none");
    for (feed, symbol) in [
        ("metatrader-b3", "WDO$N"),
        ("metatrader-b3", "WDOX26"),
        ("metatrader-tickmill", "XAUUSD"),
        ("metatrader-tickmill", "US500"),
    ] {
        let ((binding, settings), lines) = logged(|| {
            let store = AssetBubblesStore::default().shared();
            let (config, presets) = (config(EMBEDDED_DEFAULT), bubble_presets::embedded());
            AssetBinding::bind(store, &config, (feed, symbol), &presets, false)
        });
        assert_eq!(settings.look.name, REGIONS, "{symbol}");
        assert_eq!(binding.source(), AssetSource::Declared, "{symbol}");
        assert!(!lines.contains("FEED_BUBBLE_PRESET"), "{lines}");
    }
}

/// An asset saved on the removed colourful L2 look opens in the default
/// colours with one line logged, no error, and its other settings kept.
#[test]
fn an_asset_saved_on_the_removed_colourful_look_opens_bluish_and_keeps_the_rest() {
    let asset = "[assets.\"BTCUSDT\"]\nbubbles = true\n";
    let saved = SAVED.replace(asset, &format!("{asset}heat_colours = \"colourful\"\n"));
    assert_ne!(saved, SAVED);
    let (read, lines) = logged(|| bubble_assets::parse(&saved).expect("the file loads"));
    let named: Vec<_> = (lines.lines())
        .filter(|line| line.contains("HEAT_COLOURS_UNKNOWN"))
        .collect();
    assert_eq!(named.len(), 1, "{lines}");
    assert!(named[0].contains("colourful"), "{lines}");
    let entry = read.get("BTCUSDT").expect("its entry");
    assert_eq!(entry.heat_colours, None);
    assert_eq!(
        HeatmapConfig::default().heat_profile,
        quantick_orderflow::HeatColours::Bluish.profile()
    );
    let without = bubble_assets::parse(SAVED).expect("the file loads");
    assert_eq!(Some(entry), without.get("BTCUSDT"));
    assert_eq!(read.assets.len(), without.assets.len());
}

/// A config written for the built-in venues still loads, and says which of
/// its feeds sets a line nothing reads any more.
#[test]
fn a_feed_setting_an_idle_timeout_loads_and_is_told_once() {
    let text = EMBEDDED_DEFAULT.replacen(
        "id = \"binance\"\n",
        "id = \"binance\"\nidle_timeout_secs = 45\n",
        1,
    );
    let (_, lines) = logged(|| config(&text));
    let told: Vec<&str> = (lines.lines())
        .filter(|line| line.contains("FEED_SETTING_IGNORED"))
        .collect();
    assert_eq!(told.len(), 1, "{lines}");
    assert!(told[0].contains("feed=binance") && told[0].contains("can be removed"));
}
