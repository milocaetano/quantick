//! Tests for [`crate::plugins`].

use std::fs;
use std::path::Path;

use quantick_sources::plugin_catalog::PluginCatalogSource;

use crate::plugins::{
    LocalCatalogSource, PLUGIN_MANIFEST_FILE, PLUGINS_STATE_FILE, PluginRegistry,
};
use crate::scratch::ScratchDir;

fn write_plugin_manifest(dir: &Path, id: &str, name: &str, short_name: &str, chip: char) {
    fs::create_dir_all(dir).expect("create plugin dir");
    let toml = format!(
        r#"
schema = 1
id = "{id}"
name = "{name}"
short_name = "{short_name}"
chip = "{chip}"
version = "0.1.0"
description = "Provider plugin for {name}."
capabilities = ["market_data"]
command = ["quantick-plugin-{id}"]
single_connection = true
bridged = false
default_symbols = ["WINFUT"]
"#
    );
    fs::write(dir.join(PLUGIN_MANIFEST_FILE), toml).expect("write manifest");
}

#[test]
fn discover_handles_missing_root_and_invalid_manifests_without_crashing() {
    let root = ScratchDir::new("plugins-discover-diag");
    let missing = root.join("does-not-exist");
    let empty = PluginRegistry::discover(&missing);
    assert!(empty.installed().is_empty());
    assert!(empty.diagnostics().is_empty());

    let plugins_root = root.join("plugins");
    write_plugin_manifest(
        &plugins_root.join("cedro-b3"),
        "cedro-b3",
        "Cedro Crystal Data",
        "CED",
        'C',
    );
    let broken_dir = plugins_root.join("broken-plugin");
    fs::create_dir_all(&broken_dir).expect("create broken dir");
    fs::write(
        broken_dir.join(PLUGIN_MANIFEST_FILE),
        "schema = 999\nid = \"BAD ID\"\n",
    )
    .expect("write invalid manifest");

    let registry = PluginRegistry::discover(&plugins_root);
    assert_eq!(registry.installed().len(), 1);
    assert_eq!(registry.installed()[0].manifest.id, "cedro-b3");
    assert!(registry.installed()[0].enabled);
    assert_eq!(registry.diagnostics().len(), 1);
    assert!(
        registry.diagnostics()[0]
            .path
            .ends_with(Path::new("broken-plugin").join(PLUGIN_MANIFEST_FILE))
    );
}

#[test]
fn install_enable_disable_and_uninstall_roundtrip() {
    let root = ScratchDir::new("plugins-lifecycle");
    let source = root.join("staging").join("cedro-b3");
    let plugins_root = root.join("installed");

    write_plugin_manifest(&source, "cedro-b3", "Cedro Crystal Data", "CED", 'C');
    fs::write(
        source.join("config.toml"),
        "host = \"datafeed1.cedrotech.com\"\n",
    )
    .expect("write plugin config");

    let installed =
        PluginRegistry::install_from_dir(&plugins_root, &source).expect("install valid plugin");
    assert_eq!(installed.manifest.id, "cedro-b3");
    assert!(installed.enabled);
    assert!(installed.install_dir.join("config.toml").is_file());
    assert!(plugins_root.join(PLUGINS_STATE_FILE).is_file());

    let reg = PluginRegistry::discover(&plugins_root);
    assert_eq!(reg.installed().len(), 1);
    assert_eq!(reg.enabled_plugins().len(), 1);
    assert!(reg.get("cedro-b3").is_some());

    PluginRegistry::set_enabled(&plugins_root, "cedro-b3", false).expect("disable plugin");
    let reg = PluginRegistry::discover(&plugins_root);
    assert_eq!(reg.installed().len(), 1);
    assert!(reg.enabled_plugins().is_empty());
    assert!(!reg.get("cedro-b3").expect("present").enabled);

    PluginRegistry::set_enabled(&plugins_root, "cedro-b3", true).expect("re-enable plugin");
    let reg = PluginRegistry::discover(&plugins_root);
    assert_eq!(reg.enabled_plugins().len(), 1);

    PluginRegistry::uninstall(&plugins_root, "cedro-b3").expect("uninstall plugin");
    let reg = PluginRegistry::discover(&plugins_root);
    assert!(reg.installed().is_empty());
    assert!(reg.get("cedro-b3").is_none());
}

#[test]
fn install_refuses_invalid_manifest_and_set_enabled_refuses_uninstalled() {
    let root = ScratchDir::new("plugins-refusals");
    let bad_source = root.join("bad-source");
    fs::create_dir_all(&bad_source).expect("create bad source");
    fs::write(bad_source.join(PLUGIN_MANIFEST_FILE), "not valid toml = [")
        .expect("write broken toml");

    let plugins_root = root.join("plugins");
    assert!(PluginRegistry::install_from_dir(&plugins_root, &bad_source).is_err());
    assert!(PluginRegistry::set_enabled(&plugins_root, "cedro-b3", true).is_err());
    assert!(PluginRegistry::uninstall(&plugins_root, "cedro-b3").is_err());
    assert!(PluginRegistry::set_enabled(&plugins_root, "INVALID_ID", true).is_err());
}

#[test]
fn local_catalog_source_searches_and_describes_across_roots() {
    let root = ScratchDir::new("plugins-local-catalog");
    let bundled = root.join("bundled");
    let custom = root.join("custom");

    write_plugin_manifest(
        &bundled.join("cedro-b3"),
        "cedro-b3",
        "Cedro Crystal Data",
        "CED",
        'C',
    );
    write_plugin_manifest(
        &custom.join("mt5-bridge"),
        "mt5-bridge",
        "MetaTrader 5 Plugin",
        "MT5",
        '5',
    );
    // Duplicate id in second root must not shadow the first root.
    write_plugin_manifest(
        &custom.join("cedro-b3"),
        "cedro-b3",
        "Shadowed Cedro",
        "SHD",
        'S',
    );

    let catalog = LocalCatalogSource::from_dirs([&bundled, &custom]);
    assert_eq!(catalog.search("").len(), 2);
    assert_eq!(catalog.search("cedro").len(), 1);
    assert_eq!(catalog.search("MT5")[0].id, "mt5-bridge");
    assert!(catalog.search("unknown").is_empty());

    let cedro = catalog.describe("cedro-b3").expect("cedro entry");
    assert_eq!(cedro.name, "Cedro Crystal Data");
    assert_eq!(
        catalog.source_dir("cedro-b3"),
        Some(bundled.join("cedro-b3").as_path())
    );
    assert_eq!(catalog.describe("nonexistent"), None);
}

#[test]
fn register_installed_plugins_exposes_enabled_market_data_plugins_in_catalog() {
    let root = ScratchDir::new("plugins-register-catalog");
    let plugins_root = root.join("plugins");

    let cedro_dir = plugins_root.join("cedro-crystal");
    fs::create_dir_all(&cedro_dir).expect("create cedro dir");
    fs::write(
        cedro_dir.join(PLUGIN_MANIFEST_FILE),
        r#"
schema = 1
id = "cedro-crystal"
name = "Cedro Crystal Data"
short_name = "CED"
chip = "C"
version = "0.1.0"
description = "B3 market data via Cedro Crystal Data."
capabilities = ["market_data"]
command = ["quantick-plugin-cedro"]
single_connection = true
bridged = false
default_symbols = ["WINFUT", "WINZ26"]
"#,
    )
    .expect("write cedro manifest");

    write_plugin_manifest(
        &plugins_root.join("disabled-plugin"),
        "disabled-plugin",
        "Disabled Provider",
        "DIS",
        'D',
    );
    PluginRegistry::set_enabled(&plugins_root, "disabled-plugin", false)
        .expect("disable second plugin");

    let registry = PluginRegistry::discover(&plugins_root);
    let mut config: crate::config::AppConfig =
        toml::from_str(crate::config::EMBEDDED_DEFAULT).expect("embedded config parses");
    config.register_installed_plugins(&registry);

    let (venues, markets) = config.market_catalog(&crate::symbols_file::AddedSymbols::default());
    let cedro = venues
        .iter()
        .find(|venue| venue.feed_id == "cedro-crystal")
        .expect("enabled cedro-crystal plugin appears in catalog");
    assert_eq!(cedro.name, "Cedro Crystal Data");
    assert_eq!(cedro.chip, 'C');
    assert!(!cedro.bridged);
    assert_eq!(config.feed_code("cedro-crystal"), "CED");
    assert_eq!(config.plugin_id_of("cedro-crystal"), Some("cedro-crystal"));

    let cedro_symbols: Vec<&str> = markets
        .iter()
        .filter(|market| market.feed_id == "cedro-crystal")
        .map(|market| market.symbol.as_str())
        .collect();
    assert_eq!(cedro_symbols, vec!["WINFUT", "WINZ26"]);

    let win = config.bubble_asset("cedro-crystal", "WINZ26");
    assert_eq!(win.key, "WIN*");
    assert_eq!(win.preset.as_deref(), Some("mini index regions"));
    assert_eq!(
        win.mode.as_ref().and_then(|mode| mode.look_key.as_deref()),
        Some("WIN*")
    );

    let configured = config
        .feeds
        .iter_mut()
        .find(|feed| feed.id == "cedro-crystal")
        .expect("registered plugin feed");
    configured.bubble_preset = Some("default".to_string());
    let win = config.bubble_asset("cedro-crystal", "WINZ26");
    assert_eq!(win.key, "WINZ26");
    assert_eq!(win.preset.as_deref(), Some("default"));
    assert!(win.mode.is_none());

    assert!(
        venues
            .iter()
            .all(|venue| venue.feed_id != "disabled-plugin"),
        "disabled plugin must not appear in market catalog"
    );
}
