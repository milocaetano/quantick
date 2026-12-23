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
use quantick_stores::bubble_asset_store::{AssetBinding, AssetBubblesStore};
use quantick_stores::bubble_assets::{self, AssetBubbles, AssetBubblesFile, AssetSource};
use quantick_stores::bubble_look::BubbleLook;
use quantick_stores::bubble_presets::{self, BubblePreset, PresetSource};
use quantick_stores::config::{
    AppConfig, ConfigSource, EMBEDDED_DEFAULT, load_with_private_section, parse_config_source,
};

mod scratch {
    quantick_test_support::scratch!();
}

const CRYPTO: &str = "Crypto default";
const REGIONS: &str = "mini index regions";
const SAVED: &str = include_str!("fixtures/bubble-assets-removed-looks.toml");
const PRESETS: &str = include_str!("fixtures/bubbles-removed-looks.toml");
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

fn config(text: &str) -> AppConfig {
    let additions = Path::new("no-added-symbols.toml");
    parse_config_source(text, &ConfigSource::Embedded, additions).unwrap()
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
        load_with_private_section(Some(&path), &added, "private", admit).unwrap()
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

/// A pick by a removed name finds nothing, as any unknown name; "default"
/// still reads the active look.
#[test]
fn a_removed_name_picks_nothing() {
    let presets = bubble_presets::embedded();
    for name in &REMOVED[1..] {
        assert_eq!(presets.pick(name), None, "{name}");
    }
    assert_eq!(presets.pick("default"), presets.get(&presets.active));
}

/// A presets file whose only removed thing is the name it opens on is copied
/// aside too: a save writes another name there.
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
        assert!(!std::fs::read_to_string(&path).unwrap().contains(name));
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
