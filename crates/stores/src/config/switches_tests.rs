//! Tests for [`crate::config`]'s plugin switches.

use std::fs;

use crate::config::{AppConfig, ConfigSource, parse_config_source};
use crate::plugins::{PLUGIN_MANIFEST_FILE, PluginRegistry};
use crate::scratch::ScratchDir;
use quantick_sources::config::built_in_providers;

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
    assert_eq!(loaded, config(true, true));
}

#[test]
fn metatrader_switched_off_takes_its_feeds_and_its_grant() {
    let loaded = launched(config(true, false), &["metatrader"]);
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
fn a_default_feed_switched_off_gives_way_to_the_first_feed_left() {
    let loaded = launched(config(false, false), &["binance"]);
    assert_eq!(loaded.default_feed, "binance-futures");
    loaded.validate().expect("the new default resolves");
}

#[test]
fn switches_that_leave_no_market_keep_the_feeds_and_no_venue() {
    let off: Vec<&str> = built_in_providers()
        .iter()
        .map(|one| one.id.as_str())
        .collect();
    let mut declared = config(true, false);
    declared
        .feeds
        .retain(|feed| feed.manifest().id == feed.provider);
    let loaded = launched(declared.clone(), &off);
    assert_eq!(loaded.feeds, declared.feeds);
    assert_eq!(loaded.broker.launch_venue(), None);
}
