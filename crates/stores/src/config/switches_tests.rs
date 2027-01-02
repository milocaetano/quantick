//! Tests for [`crate::config`]'s plugin switches.

use std::fs;

use crate::config::{AppConfig, ConfigSource, DeclaredLayout, FeedConfig, parse_config_source};
use crate::plugins::{PLUGIN_MANIFEST_FILE, PluginRegistry};
use crate::scratch::ScratchDir;
use crate::ui_state::plan_opening;
use quantick_sources::config::built_in_providers;
use quantick_workspace::arrangement_document::SavedTab;
use quantick_workspace::market_list::{MissingPlugin, PluginMissing};
use quantick_workspace::workspace_document::Workspace;

const EMBEDDED: &str = include_str!("../../../ui-egui/config/feeds.toml");
const PLUGIN: &str = "example-broker";

/// The shipped config with both execution grants as `granted` says.
fn config(metatrader: bool, plugin: bool) -> AppConfig {
    let text = format!(
        "{EMBEDDED}\n[broker.plugins.{PLUGIN}]\nenabled = {plugin}\n\
         [broker.plugins.{PLUGIN}.symbols]\nWINFUT = {{ symbol = \"WING27\", tick = \"5\" }}\n"
    );
    let added = std::path::Path::new("no-added-symbols.toml");
    let mut config = parse_config_source(&text, &ConfigSource::Embedded, added).expect("it loads");
    config.broker.metatrader.enabled = metatrader;
    config
}

/// A home with one execution plugin installed and `off` switched off.
fn home(off: &[&str]) -> ScratchDir {
    let home = ScratchDir::new("plugin-switches");
    let root = home.join("plugins");
    fs::create_dir_all(root.join(PLUGIN)).expect("the plugin folder");
    let manifest = format!(
        "schema = 1\nid = \"{PLUGIN}\"\nname = \"Example\"\nshort_name = \"EX\"\nchip = \"E\"\n\
         version = \"0.1.0\"\ndescription = \"An execution plugin.\"\n\
         capabilities = [\"execution\"]\ncommand = [\"example\"]\nsingle_connection = true\nbridged = false\n"
    );
    fs::write(root.join(PLUGIN).join(PLUGIN_MANIFEST_FILE), manifest).expect("the manifest");
    for id in off {
        PluginRegistry::set_enabled(&root, id, false).expect("switched off");
    }
    home
}

fn launched(mut config: AppConfig, off: &[&str]) -> AppConfig {
    let home = home(off);
    let installed = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    let plugin_off = off.contains(&PLUGIN);
    assert_eq!(installed.len(), usize::from(!plugin_off), "off: {off:?}");
    config
}

#[test]
fn with_nothing_switched_off_the_config_loads_as_declared() {
    let loaded = launched(config(true, true), &[]);
    // No plugin serves the shipped default here, so another feed opens.
    let mut expected = config(true, true);
    (expected.default_feed, expected.default_symbol) =
        ("metatrader-tickmill".to_owned(), "XAUUSD".to_owned());
    for feed in expected.feeds.iter_mut().filter(|feed| feed.is_plugin()) {
        let plugin = feed.provider.clone();
        let why = PluginMissing::NotInstalled;
        feed.missing = Some(MissingPlugin { plugin, why });
    }
    assert_eq!(loaded, expected);
}

#[test]
fn metatrader_switched_off_takes_its_feeds_and_its_grant() {
    let loaded = beside_a_two_feed_plugin(&[("binance", true), ("metatrader", false)]);
    assert!(loaded.feed("metatrader-b3").is_none());
    assert!(loaded.feed("metatrader-tickmill").is_none());
    assert_eq!(loaded.broker.launch_venue(), None);
    assert!(loaded.feed("binance").is_some());
    loaded.validate().expect("what is left is a whole config");
}

#[test]
fn an_execution_plugin_switched_off_loses_its_grant() {
    let loaded = launched(config(false, true), &[PLUGIN]);
    assert_eq!(loaded.broker.launch_venue(), None);
}

#[test]
fn a_switch_on_never_grants_a_venue() {
    let home = home(&["metatrader", PLUGIN]);
    let root = home.join("plugins");
    for id in ["metatrader", PLUGIN] {
        PluginRegistry::set_enabled(&root, id, true).expect("switched on");
    }
    let mut loaded = config(false, false);
    let _ = loaded.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert_eq!(loaded.broker.launch_venue(), None);
}

#[test]
fn a_default_feed_with_no_plugin_gives_way_to_the_first_feed_that_runs() {
    // The default is Binance, which only a plugin serves and none is here.
    let loaded = launched(config(false, false), &[]);
    assert_eq!(loaded.default_feed, "metatrader-tickmill");
    loaded.validate().expect("the new default resolves");
    assert!(
        loaded.feed("binance").is_some(),
        "listed, for its chart to say so"
    );
}

#[test]
fn switches_that_leave_no_market_keep_the_feeds_and_no_venue() {
    let off: Vec<&str> = built_in_providers()
        .iter()
        .map(|one| one.id.as_str())
        .collect();
    let declared = config(true, false);
    let mut loaded = launched(declared.clone(), &off);
    loaded.feeds.iter_mut().for_each(|feed| feed.missing = None);
    assert_eq!(loaded.feeds, declared.feeds);
    assert_eq!(loaded.broker.launch_venue(), None);
}

/// The shipped config, loaded with a plugin installed that answers for both
/// Binance feeds, after `switches` are set.
fn beside_a_two_feed_plugin(switches: &[(&str, bool)]) -> AppConfig {
    let home = ScratchDir::new("plugin-two-feeds");
    let root = home.join("plugins");
    fs::create_dir_all(&root).expect("the plugins folder");
    // A program first seen after this is off until switched on.
    crate::plugins::take_baseline(&root);
    fs::create_dir_all(root.join("binance")).expect("the plugin folder");
    let manifest = "schema = 1\nid = \"binance\"\nname = \"Binance\"\nshort_name = \"BIN\"\n\
                    chip = \"B\"\nversion = \"0.1.0\"\ncapabilities = [\"market_data\"]\n\
                    command = [\"binance\"]\n\
                    [[feeds]]\nid = \"binance\"\nname = \"Spot\"\n\
                    [[feeds]]\nid = \"binance-futures\"\nname = \"Perpetual\"\n\
                    short_name = \"BINF\"\nsymbol_suffix = \".p\"\n";
    fs::write(root.join("binance").join(PLUGIN_MANIFEST_FILE), manifest).expect("the manifest");
    for (id, on) in switches {
        PluginRegistry::set_enabled(&root, id, *on).expect("switched");
    }
    let mut config = config(true, false);
    let _ = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    config
}

/// A config and a saved tab name the feed and its provider as before, and the
/// installed plugin now stands behind both.
#[test]
fn an_installed_plugin_takes_over_every_feed_it_lists() {
    let loaded = beside_a_two_feed_plugin(&[("binance", true)]);
    for (id, symbol) in [("binance", "BTCUSDT"), ("binance-futures", "BTCUSDT.p")] {
        let feed = loaded.feed(id).expect(id);
        assert_eq!(feed.provider, id, "{id}: the config's own provider");
        assert_eq!(feed.manifest().command, ["binance"], "{id}: the plugin's");
        let tab = SavedTab::new(id, symbol, DeclaredLayout::Flow, "tick:50");
        let saved = Workspace::new(true, None, 0, vec![tab], None);
        let mut config = loaded.clone();
        let opening = plan_opening(saved, &mut config, false, |split| split).expect(id);
        assert_eq!(
            (opening.feed.id.as_str(), opening.symbol.as_str()),
            (id, symbol)
        );
    }
    for (id, symbol) in [("binance", "ETHUSDT.p"), ("binance-futures", "ETHUSDT")] {
        let mut config = loaded.clone();
        config.add_symbol(id, symbol).expect("appended");
        let error = config.validate().expect_err(symbol).to_string();
        assert!(
            error.contains(&format!("feed '{id}' requires symbols")),
            "{error}"
        );
    }
}

/// Off or not yet switched on, both its feeds stay listed for their charts to
/// say so; a saved "binance-futures off" still takes that feed alone.
#[test]
fn a_two_feed_plugin_off_keeps_both_feeds_and_a_feed_switch_takes_one() {
    for (switches, spot, futures) in [
        (&[("binance", false)][..], true, true),
        (&[][..], true, true),
        (
            &[("binance", false), ("binance-futures", false)][..],
            true,
            false,
        ),
        (
            &[("binance", true), ("binance-futures", false)][..],
            true,
            false,
        ),
    ] {
        let loaded = beside_a_two_feed_plugin(switches);
        let left = ["binance", "binance-futures"].map(|id| loaded.feed(id).is_some());
        assert_eq!(left, [spot, futures], "{switches:?}");
        let on = switches.contains(&("binance", true));
        assert_eq!(loaded.default_feed == "binance", on, "{switches:?}");
        loaded.validate().expect("what is left is a whole config");
    }
}

/// The config names a provider only a plugin serves: switched off, its feed
/// stays for its chart to say so, and is never the one opened by itself.
#[test]
fn a_feed_only_a_plugin_serves_stays_when_the_plugin_is_off() {
    let mut config = config(false, false);
    config.default_feed = "hyperliquid".to_owned();
    let home = home(&[]);
    let root = home.join("plugins");
    fs::create_dir_all(root.join("hyperliquid")).expect("the plugin folder");
    let manifest = "schema = 1\nid = \"hyperliquid\"\nname = \"H\"\nshort_name = \"H\"\n\
         chip = \"H\"\nversion = \"0.1.0\"\ncapabilities = [\"market_data\"]\n\
         command = [\"example\"]\nsingle_connection = true\nbridged = false\n";
    let path = root.join("hyperliquid").join(PLUGIN_MANIFEST_FILE);
    fs::write(path, manifest).expect("the manifest");
    PluginRegistry::set_enabled(&root, "hyperliquid", false).expect("switched off");

    let _ = config.load_installed_plugins_from_home(Some(home.to_path_buf()));

    let feed = config.feed("hyperliquid").expect("still declared");
    assert!(feed.installed.is_none());
    assert_ne!(config.default_feed, "hyperliquid");
}

/// A provider nobody installed, a misspelt one too, loads: its feed is listed
/// for its chart to say so, and is never the one opened by itself.
#[test]
fn a_provider_no_plugin_answers_loads_listed_and_never_opens_by_itself() {
    for provider in ["metatarder", "acme-markets"] {
        let mut config = config(false, false);
        let added = FeedConfig::new("other", "Other", provider, &["X"]);
        config.feeds.push(added);
        config.default_feed = "other".to_owned();
        config.default_symbol = "X".to_owned();
        let loaded = launched(config, &[]);
        assert!(loaded.feed("other").is_some(), "{provider}: listed");
        assert_ne!(loaded.default_feed, "other", "{provider}");
        loaded.validate().expect("what is left is a whole config");
    }
}

/// A feed nothing answers carries no claim about how its prints are known.
#[test]
fn a_feed_with_no_plugin_makes_no_claim_about_its_prints() {
    let config = config(false, false);
    assert_eq!(config.print_note("hyperliquid", None, false), None);
}

#[test]
fn a_provider_is_on_off_or_not_installed_by_what_answers_it() {
    let home = home(&[PLUGIN]);
    let root = home.join("plugins");
    let off = PluginRegistry::discover(&root);
    PluginRegistry::set_enabled(&root, PLUGIN, true).expect("switched on");
    let on = PluginRegistry::discover(&root);
    let rows = [
        ("installed and on", &on, PLUGIN, None),
        ("installed and off", &off, PLUGIN, Some(PluginMissing::Off)),
        (
            "only named by a feed",
            &on,
            "binance",
            Some(PluginMissing::NotInstalled),
        ),
        ("built in", &on, "metatrader", None),
    ];
    for (row, registry, provider, expected) in rows {
        let why = registry.missing(provider).map(|missing| missing.why);
        assert_eq!(why, expected, "{row}");
    }
}

/// A home with each `(folder, manifest)` of `plugins`, `off` switched off.
fn plugins_home(plugins: &[(&str, String)], off: &[&str]) -> ScratchDir {
    let home = ScratchDir::new("plugin-answers");
    let root = home.join("plugins");
    for (id, manifest) in plugins {
        fs::create_dir_all(root.join(id)).expect("the plugin folder");
        fs::write(root.join(id).join(PLUGIN_MANIFEST_FILE), manifest).expect("the manifest");
        let on = !off.contains(id);
        PluginRegistry::set_enabled(&root, id, on).expect("switched");
    }
    home
}

/// A market data plugin `id` that also offers the feed `offers`.
fn answering(id: &str, name: &str, offers: &str) -> String {
    format!(
        "schema = 1\nid = \"{id}\"\nname = \"{name}\"\nshort_name = \"EX\"\nchip = \"E\"\n\
         version = \"0.1.0\"\ndescription = \"Fake.\"\ncapabilities = [\"market_data\"]\n\
         command = [\"example\"]\nsingle_connection = false\nbridged = false\n\
         [[feeds]]\nid = \"{offers}\"\nname = \"{offers}\"\nsymbols = [\"X\"]\n"
    )
}

#[test]
fn one_plugin_off_is_named_for_each_provider_it_answers() {
    let manifest = answering("binance", "Binance plugin", "binance-futures");
    let home = plugins_home(&[("binance", manifest)], &["binance"]);
    let mut loaded = config(false, false);
    let _ = loaded.load_installed_plugins_from_home(Some(home.to_path_buf()));
    let (venues, _) = loaded.market_catalog(&Default::default());
    for feed in ["binance", "binance-futures"] {
        let venue = venues.iter().find(|venue| venue.feed_id == feed);
        let missing = venue.and_then(|venue| venue.missing.clone());
        let named = missing.map(|missing| (missing.plugin, missing.why));
        let expected = ("Binance plugin".to_owned(), PluginMissing::Off);
        assert_eq!(named, Some(expected), "{feed}");
    }
}

#[test]
fn a_provider_another_enabled_plugin_offers_is_not_missing() {
    let own = answering("x", "X", "x");
    let other = answering("y", "Y", "x");
    let home = plugins_home(&[("x", own), ("y", other)], &["x"]);
    let registry = PluginRegistry::discover(&home.join("plugins"));
    assert_eq!(registry.missing("x"), None);
}

#[test]
fn a_plugin_folder_that_cannot_be_read_is_not_called_only_not_installed() {
    let home = plugins_home(&[("broken", "not a manifest".to_owned())], &[]);
    let registry = PluginRegistry::discover(&home.join("plugins"));
    let why = registry.missing("binance").expect("missing");
    assert!(why.advice().contains("could not be read"));
}
