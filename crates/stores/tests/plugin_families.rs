//! What a plugin's `asset_families` does to the trader's saved drawings and to
//! an execution plugin's charts, over whole launches: the installed manifest,
//! the shipped config, the cockpit's own open and exit.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, parse_config_source};
use quantick_stores::market_settings::{
    DrawingKey, MARKET_SETTINGS_FILE, flush, open_cockpit, reserve_layout_identities,
};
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
const BUILT_IN: &str = "metatrader-b3";

/// The block on the execution plugin the config grants.
fn block_of(config: &AppConfig, feed: &str, symbol: &str) -> Option<String> {
    let venue = config.broker.granted_venues().pop();
    config.execution_block(venue.as_ref(), feed, symbol)
}

/// The manifest with `families` as its declaration; `None` leaves it out.
fn declaring(families: Option<&str>) -> String {
    let lines = MANIFEST.lines();
    let others: Vec<&str> = lines
        .filter(|line| !line.starts_with("asset_families"))
        .collect();
    assert_eq!(others.len() + 1, MANIFEST.lines().count());
    let declared = families.map(|families| format!("asset_families = {families}\n"));
    // Before the rest: after its tables a key would belong to the last one.
    declared.unwrap_or_default() + &others.join("\n")
}

/// `text` as a launch loads it: `manifest` installed, or no plugin at all,
/// and `switches` as the file of enabled plugins.
fn launch(text: &str, manifest: Option<&str>, switches: Option<&str>) -> AppConfig {
    let no_additions = Path::new("no-added-symbols.toml");
    let mut config = parse_config_source(text, &ConfigSource::Embedded, no_additions).unwrap();
    let home = ScratchDir::new("plugin-families-plugins");
    let folder = home.join("plugins").join("installed");
    std::fs::create_dir_all(&folder).unwrap();
    if let Some(manifest) = manifest {
        std::fs::write(folder.join("plugin.toml"), manifest).unwrap();
    }
    if let Some(switches) = switches {
        std::fs::write(home.join("plugins").join("plugins-state.toml"), switches).unwrap();
    }
    let _ = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    config
}

fn installed(manifest: &str) -> AppConfig {
    let config = launch(EMBEDDED_DEFAULT, Some(manifest), None);
    assert!(config.feed(PLUGIN).is_some(), "the plugin's feed is there");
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

/// The drawings key a chart of `symbol` on `venue` has in this launch.
fn chart(store: &LayoutStore, venue: &str, symbol: &str) -> DrawingKey {
    let asset = store.market().market_key(venue, symbol).asset;
    DrawingKey::of_pane(venue, asset, None).in_scope(DrawingScope {
        workspace: 7,
        layout: LayoutId(1),
    })
}

fn level(price: f64) -> SavedDrawing {
    toml::from_str(&format!(
        "id = 1\nname = \"line-1\"\ntool = \"horizontal-line\"\n\
         points = [{{ time_ms = 1000, price = {price:?}, bar = 0.0 }}]\n\
         band = {{ axis = \"price\" }}\ncolor = [255, 200, 0, 255]\n\
         width_px = 1.5\nfill_alpha = 0\n"
    ))
    .unwrap()
}

/// The trader draws one line on the chart, which had none.
fn draw(store: &mut LayoutStore, venue: &str, symbol: &str, price: f64) {
    let key = chart(store, venue, symbol);
    assert!(store.market().settings().drawings(&key).is_empty());
    let market = store.market_mut();
    market
        .settings_mut()
        .replace(&key, vec![level(price)], |_| true);
    market.mark_changed(Instant::now());
}

fn shown(store: &LayoutStore, venue: &str, symbol: &str) -> Vec<f64> {
    let key = chart(store, venue, symbol);
    let items = store.market().settings().drawings(&key).iter();
    items.map(|item| item.points[0].price).collect()
}

fn exit(mut store: LayoutStore) {
    let now = Instant::now();
    reserve_layout_identities(&mut store, now).unwrap();
    flush(&mut store, now);
}

#[test]
fn a_declared_family_leaves_dated_drawings_in_the_file_and_dropping_it_shows_them_again() {
    let home = ScratchDir::new("plugin-families-kept");
    let silent = declaring(None);
    let mut store = open(&home, installed(&silent));
    draw(&mut store, PLUGIN, "WINFUT", 1.0);
    draw(&mut store, PLUGIN, "WING27", 2.0);
    let now = Instant::now();
    (store.market_mut()).set_bar_progress(PLUGIN, "WING27", false, now);
    let dated = ["WINFUT", "WING27"].map(|symbol| chart(&store, PLUGIN, symbol));
    let kept = dated.clone().map(|key| {
        let settings = store.market().settings();
        settings.drawings(&key).to_vec()
    });
    exit(store);

    let file = home.join(MARKET_SETTINGS_FILE);
    let before = std::fs::read_to_string(&file).unwrap();
    let mut store = open(&home, installed(MANIFEST));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    for symbol in ["WINFUT", "WING27"] {
        assert!(shown(&store, PLUGIN, symbol).is_empty(), "{symbol}");
        assert!(store.market().bar_progress_on(PLUGIN, symbol), "{symbol}");
    }
    draw(&mut store, PLUGIN, "WING27", 3.0);
    exit(store);

    let store = open(&home, installed(MANIFEST));
    assert_eq!(shown(&store, PLUGIN, "WINFUT"), [3.0], "one market");
    for (key, items) in dated.iter().zip(&kept) {
        assert_eq!(store.market().settings().drawings(key), items, "{key:?}");
    }
    exit(store);

    let store = open(&home, installed(&silent));
    assert_eq!(shown(&store, PLUGIN, "WINFUT"), [1.0]);
    assert_eq!(shown(&store, PLUGIN, "WING27"), [2.0]);
    assert!(store.market().bar_progress_on(PLUGIN, "WINFUT"));
    assert!(!store.market().bar_progress_on(PLUGIN, "WING27"));
    exit(store);
    let store = open(&home, installed(MANIFEST));
    assert_eq!(shown(&store, PLUGIN, "WINFUT"), [3.0], "declared again");
}

#[test]
fn a_family_joins_its_contracts_on_its_own_feed_and_nothing_else() {
    let markets = [
        (PLUGIN, "WINFUT", 1.0),
        (PLUGIN, "WDOFUT", 2.0),
        (PLUGIN, "PETR4", 3.0),
        (BUILT_IN, "WIN$N", 4.0),
        (BUILT_IN, "WDO$N", 5.0),
        ("binance", "WINUSDT", 6.0),
        ("replay", "WING27", 7.0),
    ];
    let home = ScratchDir::new("plugin-families-apart");
    let mut store = open(&home, installed(MANIFEST));
    // `draw` refuses a chart that already shows another market's line.
    for (venue, symbol, price) in markets {
        draw(&mut store, venue, symbol, price);
    }
    exit(store);
    let store = open(&home, installed(MANIFEST));
    for (venue, symbol, price) in markets {
        assert_eq!(shown(&store, venue, symbol), [price], "{venue} {symbol}");
    }
    assert_eq!(shown(&store, PLUGIN, "WING27"), [1.0], "a contract of it");
    assert_eq!(shown(&store, BUILT_IN, "WING27"), [4.0]);
    for lookalike in ["WIZ27", "BWIN27", "win", "PETR3"] {
        assert!(shown(&store, PLUGIN, lookalike).is_empty(), "{lookalike}");
    }
}

#[test]
fn a_launch_without_the_plugin_loses_no_drawing_and_files_none_elsewhere() {
    let symbols = [("WINFUT", 1.0), ("WDOFUT", 2.0), ("PETR4", 3.0)];
    let off = format!("[enabled]\n{PLUGIN} = false\n");
    for (row, manifest, switches) in [
        ("not installed", None, None),
        ("switched off", Some(MANIFEST), Some(off.as_str())),
    ] {
        let home = ScratchDir::new("plugin-families-absent");
        let mut store = open(&home, installed(MANIFEST));
        for (symbol, price) in symbols {
            draw(&mut store, PLUGIN, symbol, price);
        }
        let keys = symbols.map(|(symbol, _)| chart(&store, PLUGIN, symbol));
        exit(store);

        let without = launch(EMBEDDED_DEFAULT, manifest, switches);
        assert!(without.feed(PLUGIN).is_none(), "{row}");
        let mut store = open(&home, without);
        for ((symbol, _), key) in symbols.iter().zip(&keys) {
            assert_eq!(&chart(&store, PLUGIN, symbol), key, "{row}: {symbol}");
        }
        draw(&mut store, BUILT_IN, "WIN$N", 9.0);
        exit(store);

        let store = open(&home, installed(MANIFEST));
        for (symbol, price) in symbols {
            assert_eq!(shown(&store, PLUGIN, symbol), [price], "{row}: {symbol}");
        }
        assert_eq!(shown(&store, BUILT_IN, "WIN$N"), [9.0], "{row}");
    }
}

/// `WINFUT` is mapped to its own market's contract, `WDOFUT` to another
/// market's, `PETR4` to nothing.
#[test]
fn a_chart_trades_only_where_the_installed_families_make_its_map_one_market() {
    let text = format!(
        "{EMBEDDED_DEFAULT}\n[broker.plugins.example-broker]\nenabled = true\n\
         [broker.plugins.example-broker.symbols]\n\
         WINFUT = {{ symbol = \"WING27\", tick = \"5\" }}\n\
         WDOFUT = {{ symbol = \"WING27\", tick = \"5\" }}\n"
    );
    let good = r#"["WIN*", "WDO*"]"#;
    let off = format!("[enabled]\n{PLUGIN} = false\n");
    let absent = &["'WINFUT'", "does not offer"][..];
    let alone = &["'WINFUT'", "'WING27'", "two assets"][..];
    let rows = [
        ("both families", good, None, None),
        (
            "two families claim the contract, the longer one wins",
            r#"["WIN*", "WDO*", "WING*"]"#,
            None,
            Some(&["'WIN*'", "'WING*'", "two assets"][..]),
        ),
        (
            "a bare wildcard names nothing",
            r#"["*"]"#,
            None,
            Some(alone),
        ),
        ("no wildcard, no contract", r#"["WIN"]"#, None, Some(alone)),
        (
            "a padded name refuses the plugin",
            r#"[" WIN*"]"#,
            None,
            Some(absent),
        ),
        ("a text, not a list", r#""WIN*""#, None, Some(absent)),
        (
            "a plugin switched off",
            good,
            Some(off.as_str()),
            Some(absent),
        ),
    ];
    for (row, families, switches, win) in rows {
        let config = launch(&text, Some(&declaring(Some(families))), switches);
        assert!(config.feed(BUILT_IN).is_some(), "{row}: the launch goes on");
        let block = block_of(&config, PLUGIN, "WINFUT");
        assert_eq!(block.is_some(), win.is_some(), "{row}: {block:?}");
        let block = block.unwrap_or_default();
        for name in win.into_iter().flatten() {
            assert!(block.contains(name), "{row}: {block}");
        }
        for (chart, named) in [("WDOFUT", "'WING27'"), ("PETR4", "not in")] {
            let block = block_of(&config, PLUGIN, chart).expect(row);
            assert!(block.contains(named), "{row}: {chart}: {block}");
        }
    }
    let disabled = text.replace("enabled = true\n[broker.plugins", "[broker.plugins");
    assert_ne!(disabled, text);
    let config = launch(&disabled, Some(MANIFEST), None);
    for chart in ["WINFUT", "WDOFUT", "PETR4"] {
        assert_eq!(block_of(&config, PLUGIN, chart), None, "{chart}");
    }
}
