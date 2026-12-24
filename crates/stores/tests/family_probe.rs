//! Independent probe of the copy into an asset family, driven through the
//! installed plugin's manifest and the cockpit's own open, save and exit.
//! A test named `fault_` pins what is wrong today, beside a control.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_stores::config::{
    AppConfig, ConfigSource, EMBEDDED_DEFAULT, ProviderKind, parse_config_source,
};
use quantick_stores::market_settings::{
    DrawingKey, MARKET_SETTINGS_FILE, MarketSettings, commit_all, commit_layouts, drawing_autosave,
    flush, open_cockpit, parse_settings, propose_identity, reserve_layout_identities, save,
};
use quantick_workspace::drawing_identity::TargetResolveError;
use quantick_workspace::layout_document::{LayoutId, SavedDrawing};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::DrawingScope;
use std::path::Path;
use std::time::Instant;

mod scratch {
    quantick_test_support::scratch!();
}
use scratch::ScratchDir;

const MANIFEST: &str = include_str!("../../../plugins/cedro/plugin.toml");
const PLUGIN: &str = "cedro-crystal";
const SCOPE: DrawingScope = DrawingScope {
    workspace: 7,
    layout: LayoutId(1),
};

/// The plugin as installed before it declared families.
fn old_manifest() -> String {
    let lines = MANIFEST.lines();
    let kept: Vec<&str> = lines
        .filter(|line| !line.starts_with("asset_families"))
        .collect();
    assert_eq!(kept.len() + 1, MANIFEST.lines().count());
    kept.join("\n")
}

/// The shipped config as a launch builds it, with this plugin installed.
fn launch(manifest: Option<&str>) -> AppConfig {
    let no_additions = Path::new("no-added-symbols.toml");
    let mut config =
        parse_config_source(EMBEDDED_DEFAULT, &ConfigSource::Embedded, no_additions).unwrap();
    let home = ScratchDir::new("family-probe-plugins");
    if let Some(manifest) = manifest {
        let folder = home.join("plugins").join("installed");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("plugin.toml"), manifest).unwrap();
    }
    let found = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert_eq!(found.len(), usize::from(manifest.is_some()));
    config
}

fn open(home: &Path, config: AppConfig) -> LayoutStore {
    open_cockpit(
        config,
        home.join("layouts.toml"),
        home.join("indicators.toml"),
        home.join(MARKET_SETTINGS_FILE),
    )
}

fn key(venue: &str, asset: &str) -> DrawingKey {
    DrawingKey::of_pane(venue, asset.to_owned(), None).in_scope(SCOPE)
}

fn plugin(asset: &str) -> DrawingKey {
    key(PLUGIN, asset)
}

fn line(id: u64, price: f64) -> SavedDrawing {
    toml::from_str(&format!(
        "id = {id}\nname = \"line-{id}\"\ntool = \"horizontal-line\"\n\
         points = [{{ time_ms = 1000, price = {price:?}, bar = 0.0 }}]\n\
         band = {{ axis = \"price\" }}\ncolor = [255, 200, 0, 255]\n\
         width_px = 1.5\nfill_alpha = 0\n"
    ))
    .unwrap()
}

fn file_with(sets: &[(DrawingKey, Vec<SavedDrawing>)], paused: &[&str]) -> MarketSettings {
    let mut settings = MarketSettings::default();
    for (key, items) in sets {
        settings.replace(key, items.clone(), |_| true);
    }
    for asset in paused {
        settings.set_drawing_autosave(&plugin(asset), false);
    }
    settings
}

fn home_with(label: &str, settings: &MarketSettings) -> ScratchDir {
    let home = ScratchDir::new(label);
    save(&home.join(MARKET_SETTINGS_FILE), settings).unwrap();
    home
}

fn text(home: &Path) -> String {
    std::fs::read_to_string(home.join(MARKET_SETTINGS_FILE)).unwrap()
}

fn prices(settings: &MarketSettings, key: &DrawingKey) -> Vec<f64> {
    let items = settings.drawings(key).iter();
    let mut prices: Vec<f64> = items.map(|item| item.points[0].price).collect();
    prices.sort_by(f64::total_cmp);
    prices
}

fn shown(store: &LayoutStore, asset: &str) -> Vec<f64> {
    prices(store.market().settings(), &plugin(asset))
}

/// The trader's edit: this chart now holds `items`.
fn draw(store: &mut LayoutStore, key: &DrawingKey, items: Vec<SavedDrawing>) {
    let market = store.market_mut();
    market.settings_mut().replace(key, items, |_| true);
    market.mark_changed(Instant::now());
}

/// Workspace Save, then the write on the way out.
fn save_and_exit(mut store: LayoutStore) {
    let now = Instant::now();
    reserve_layout_identities(&mut store, now).unwrap();
    commit_layouts(&mut store).unwrap();
    flush(&mut store, now);
}

#[test]
fn an_updated_plugin_shows_every_contract_and_leaves_other_markets_alone() {
    let others = [
        key("metatrader-b3", "WIN*"),
        key("replay", "WIN*"),
        key("binance", "WINUSDT"),
        plugin("PETR4"),
        plugin("WI"),
    ];
    let mut sets = vec![
        (plugin("WINFUT"), vec![line(1, 1.0)]),
        (plugin("WINZ26"), vec![line(1, 2.0)]),
        (plugin("WING27"), vec![line(1, 3.0)]),
        (plugin("WDOFUT"), vec![line(1, 4.0)]),
    ];
    sets.extend(others.iter().map(|key| (key.clone(), vec![line(1, 9.0)])));
    let before = file_with(&sets, &[]);
    let home = home_with("family-probe-first", &before);

    let store = open(&home, launch(Some(&old_manifest())));
    assert!(shown(&store, "WIN*").is_empty());
    assert_eq!(shown(&store, "WING27"), [3.0]);

    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [1.0, 2.0, 3.0]);
    assert_eq!(shown(&store, "WDO*"), [4.0]);
    let settings = store.market().settings();
    for (key, items) in &sets {
        assert_eq!(settings.drawings(key), items, "{key:?}");
    }
    assert_eq!(&parse_settings(&text(&home)).unwrap(), settings);

    let first = text(&home);
    drop(open(&home, launch(Some(MANIFEST))));
    assert_eq!(text(&home), first, "a second launch writes nothing");
}

/// Launch 2 with the families: draw a line, Save, exit, launch again. Answers
/// whether the family saved it, and whether "Save drawing" set back on in the
/// same session, after the line was drawn, did.
fn new_line_kept(paused: &[&str], contracts: &[&str], family_holds: bool) -> (bool, bool) {
    let family = plugin("WIN*");
    let mut answers = Vec::new();
    for back_on in [false, true] {
        let mut sets: Vec<_> = contracts
            .iter()
            .zip([100.0, 200.0])
            .map(|(asset, price)| (plugin(asset), vec![line(1, price)]))
            .collect();
        if family_holds {
            sets.push((family.clone(), vec![line(1, 50.0)]));
        }
        let home = home_with("family-probe-paused", &file_with(&sets, paused));
        let mut store = open(&home, launch(Some(MANIFEST)));
        let mut items = store.market().settings().drawings(&family).to_vec();
        items.push(line(90, 999.0));
        draw(&mut store, &family, items);
        assert!(shown(&store, "WIN*").contains(&999.0), "on the chart");
        if back_on {
            drawing_autosave(&mut store, &family, Some(true), Instant::now()).unwrap();
        }
        save_and_exit(store);
        let store = open(&home, launch(Some(MANIFEST)));
        answers.push(shown(&store, "WIN*").contains(&999.0));
    }
    (answers[0], answers[1])
}

#[test]
fn fault_one_paused_contract_pauses_the_family_and_new_lines_are_lost() {
    let both = ["WINZ26", "WING27"];
    let rows: [(&str, &[&str], &[&str], bool, bool); 9] = [
        ("none", &[], &both, false, true),
        ("the old one", &["WINZ26"], &both, false, false),
        ("the current one", &["WING27"], &both, false, false),
        ("both", &both, &both, false, false),
        ("none, family in use", &[], &both, true, true),
        ("the old one, family in use", &["WINZ26"], &both, true, true),
        ("the current one, in use", &["WING27"], &both, true, true),
        ("both, family in use", &both, &both, true, true),
        // The current contract saves too, but nothing was drawn on it, so the
        // file does not name it: "every copied contract was off" holds.
        (
            "the old one, the current one clean",
            &["WINZ26"],
            &["WINZ26"],
            false,
            false,
        ),
    ];
    for (row, paused, contracts, family_holds, kept) in rows {
        let found = new_line_kept(paused, contracts, family_holds);
        assert_eq!(found, (kept, true), "saving off on: {row}");
    }
}

/// The same day without the family: the current contract keeps its line.
#[test]
fn control_a_paused_old_contract_does_not_pause_the_current_one() {
    let sets = [
        (plugin("WINZ26"), vec![line(1, 100.0)]),
        (plugin("WING27"), vec![line(1, 200.0)]),
    ];
    let home = home_with("family-probe-control", &file_with(&sets, &["WINZ26"]));
    let mut store = open(&home, launch(Some(&old_manifest())));
    draw(
        &mut store,
        &plugin("WING27"),
        vec![line(1, 200.0), line(90, 999.0)],
    );
    save_and_exit(store);
    let store = open(&home, launch(Some(&old_manifest())));
    assert_eq!(shown(&store, "WING27"), [200.0, 999.0]);
}

#[test]
fn fault_lines_moved_or_deleted_since_a_roll_come_back_from_the_old_contract() {
    let mut moved = line(1, 100.0);
    let identity = propose_identity(Path::new("m"), &plugin("WINZ26"), 1, None, |bytes| {
        bytes.fill(7);
        Ok(())
    })
    .unwrap();
    moved.durable_identity = Some(identity.clone());
    let sets = [(
        plugin("WINZ26"),
        vec![moved.clone(), line(2, 200.0), line(3, 300.0)],
    )];
    let home = home_with("family-probe-roll", &file_with(&sets, &[]));
    let mut store = open(&home, launch(Some(&old_manifest())));
    let (_, carried) = store.market_mut().carry_roll(PLUGIN, "WINZ26", "WING27");
    assert_eq!(carried, 3);
    // Line 1 is moved, line 2 deleted, line 3 left alone.
    moved.points[0].price = 150.0;
    draw(&mut store, &plugin("WING27"), vec![moved, line(3, 300.0)]);
    commit_all(store.market_mut()).unwrap();

    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WING27"), [150.0, 300.0], "what he had");
    assert_eq!(shown(&store, "WIN*"), [100.0, 150.0, 200.0, 300.0]);
    let held = store.market().settings().drawings(&plugin("WIN*"));
    let same = held
        .iter()
        .filter(|item| item.durable_identity.as_ref() == Some(&identity));
    assert_eq!(same.count(), 2, "one identity on two lines");
}

/// A line on all timeframes in both contracts, untouched since the roll, but
/// kept in the older contract the way an earlier build filed it.
#[test]
fn fault_one_untouched_all_timeframes_line_shows_twice() {
    let mut shared = line(1, 100.0);
    shared.shared = true;
    let sets = [
        (plugin("WINZ26"), vec![shared.clone()]),
        (plugin("WING27").all_timeframes_key(), vec![shared]),
    ];
    let home = home_with("family-probe-shared", &file_with(&sets, &[]));
    let store = open(&home, launch(Some(MANIFEST)));
    let settings = store.market().settings();
    let on_chart = |asset| settings.pane_drawings(&plugin(asset), "tick:1").len();
    assert_eq!((on_chart("WINZ26"), on_chart("WING27")), (1, 1));
    assert_eq!(on_chart("WIN*"), 2);
}

#[test]
fn fault_after_an_older_build_saves_moved_and_deleted_lines_return() {
    let sets = [(plugin("WING27"), vec![line(1, 100.0), line(2, 200.0)])];
    let home = home_with("family-probe-older", &file_with(&sets, &[]));
    let mut store = open(&home, launch(Some(MANIFEST)));
    draw(&mut store, &plugin("WIN*"), vec![line(1, 150.0)]);
    commit_all(store.market_mut()).unwrap();
    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [150.0], "the new build alone");
    drop(store);

    // An older build reads the file, ignores the record and saves without it.
    let written = text(&home);
    let (kept, _) = written.split_once("[[family_moves]]").unwrap();
    std::fs::write(home.join(MARKET_SETTINGS_FILE), kept).unwrap();
    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [100.0, 150.0, 200.0]);
}

/// One launch in which the plugin is not found uses the families of the other
/// feeds, and spends the one copy its market has.
#[test]
fn fault_a_launch_without_the_plugin_spends_the_copy() {
    let sets = [(plugin("WDOFUT"), vec![line(1, 100.0)])];
    for (absent_once, expected) in [(false, vec![100.0, 200.0]), (true, vec![100.0])] {
        let home = home_with("family-probe-absent", &file_with(&sets, &[]));
        if absent_once {
            drop(open(&home, launch(None)));
        }
        let mut store = open(&home, launch(Some(&old_manifest())));
        assert_eq!(shown(&store, "WDOFUT"), [100.0]);
        draw(
            &mut store,
            &plugin("WDOFUT"),
            vec![line(1, 100.0), line(2, 200.0)],
        );
        commit_all(store.market_mut()).unwrap();
        let store = open(&home, launch(Some(MANIFEST)));
        assert_eq!(shown(&store, "WDO*"), expected, "absent: {absent_once}");
        assert_eq!(shown(&store, "WDOFUT"), [100.0, 200.0], "in the file");
    }
}

#[test]
fn a_line_that_had_an_alarm_refuses_a_new_one_under_the_family() {
    let entropy = |bytes: &mut [u8]| {
        bytes.fill(7);
        Ok(())
    };
    let (path, dated) = (Path::new("m"), plugin("WING27"));
    let held = propose_identity(path, &dated, 1, None, entropy).unwrap();
    let again = |key: &DrawingKey| propose_identity(path, key, 1, Some(held.clone()), entropy);
    assert!(again(&dated).is_ok());
    assert_eq!(
        again(&plugin("WIN*")),
        Err(TargetResolveError::SourceChanged)
    );
}

#[test]
fn a_failed_write_loses_nothing_and_the_next_launch_copies() {
    let sets = [(plugin("WING27"), vec![line(1, 100.0), line(2, 200.0)])];
    let home = home_with("family-probe-failed", &file_with(&sets, &[]));
    let before = text(&home);
    // The write goes through this sibling; a folder there makes it fail.
    let obstacle = home.join(format!("{MARKET_SETTINGS_FILE}.tmp"));
    std::fs::create_dir(&obstacle).unwrap();
    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [100.0, 200.0], "shown all the same");
    assert_eq!(text(&home), before, "the file is untouched");
    drop(store);

    // Killed in the middle of a write: half a sibling beside a whole file.
    std::fs::remove_dir(&obstacle).unwrap();
    std::fs::write(&obstacle, &before[..before.len() / 2]).unwrap();
    let mut store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [100.0, 200.0]);
    draw(&mut store, &plugin("WIN*"), vec![line(1, 100.0)]);
    commit_all(store.market_mut()).unwrap();
    let store = open(&home, launch(Some(MANIFEST)));
    assert_eq!(shown(&store, "WIN*"), [100.0], "the deletion holds");
}

#[test]
fn an_unreadable_or_partly_valid_file_is_set_aside_whole() {
    let sets = [(plugin("WING27"), vec![line(1, 100.0), line(2, 200.0)])];
    let good = file_with(&sets, &[]);
    let home = home_with("family-probe-broken", &good);
    let whole = text(&home);
    let broken = [
        whole[..whole.len() * 2 / 3].to_owned(),
        whole.replacen("price = 100.0", "price = \"x\"", 1),
        whole.replacen("version = 2", "version = 99", 1),
    ];
    for (row, bad) in broken.iter().enumerate() {
        assert_ne!(*bad, whole, "row {row}");
        std::fs::write(home.join(MARKET_SETTINGS_FILE), bad).unwrap();
        let store = open(&home, launch(Some(MANIFEST)));
        assert_eq!(store.market().settings().drawing_count(), 0, "row {row}");
        let kept = std::fs::read_dir(home.path())
            .unwrap()
            .filter_map(|entry| std::fs::read_to_string(entry.unwrap().path()).ok())
            .any(|content| content == *bad);
        assert!(kept, "row {row}: the file is still there under some name");
    }
}

/// The two charts of one contract: the plugin's and the built-in feed's.
#[test]
fn two_providers_of_one_contract_keep_separate_drawings() {
    let sets = [
        (plugin("WING27"), vec![line(1, 100.0)]),
        (key("metatrader-b3", "WIN*"), vec![line(1, 200.0)]),
    ];
    let home = home_with("family-probe-two", &file_with(&sets, &[]));
    let config = launch(Some(MANIFEST));
    let kind = |id| config.provider_of(id);
    assert_eq!(kind(PLUGIN), Some(ProviderKind::Plugin));
    assert_eq!(kind("metatrader-b3"), Some(ProviderKind::MetaTrader));
    assert_eq!(config.market_asset("metatrader-b3", "WING27"), "WIN*");
    let store = open(&home, config);
    assert_eq!(shown(&store, "WIN*"), [100.0]);
    let built_in = key("metatrader-b3", "WIN*");
    assert_eq!(prices(store.market().settings(), &built_in), [200.0]);
}
