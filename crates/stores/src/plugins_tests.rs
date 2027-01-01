//! Tests for [`crate::plugins`].

use std::fs;
use std::path::Path;

use crate::plugins::{PLUGIN_MANIFEST_FILE, PLUGINS_STATE_FILE, PluginRegistry};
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
    assert!(!installed.enabled, "a new program starts off");
    PluginRegistry::set_enabled(&plugins_root, "cedro-b3", true).expect("turn on");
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
    let mut config: crate::config::AppConfig = crate::config::embedded();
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
    assert_eq!(config.provider_of("cedro-crystal"), Some("cedro-crystal"));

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
    configured.bubble_preset = Some("Crypto default".to_string());
    let win = config.bubble_asset("cedro-crystal", "WINZ26");
    assert_eq!(win.key, "WINZ26");
    assert_eq!(win.preset.as_deref(), Some("Crypto default"));
    assert!(win.mode.is_none());

    assert!(
        venues
            .iter()
            .all(|venue| venue.feed_id != "disabled-plugin"),
        "disabled plugin must not appear in market catalog"
    );
}

#[test]
fn a_broken_state_file_is_kept_and_reported() {
    let root = ScratchDir::new("plugins-state-kept");
    write_plugin_manifest(&root.join("cedro-b3"), "cedro-b3", "Cedro", "CED", 'C');
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &root.join(PLUGINS_STATE_FILE),
        |_| {
            let registry = PluginRegistry::discover(&root);
            assert_eq!(registry.installed().len(), 1, "defaults still load");
            assert_eq!(registry.diagnostics().len(), 1, "the trader is told");
        },
        |_| PluginRegistry::set_enabled(&root, "cedro-b3", false).unwrap(),
    );
}

/// `cedro-b3` installed and switched off, and a newer source beside it.
fn installed_and_off(tag: &str) -> (ScratchDir, std::path::PathBuf, std::path::PathBuf) {
    let root = ScratchDir::new(tag);
    let source = root.join("staging");
    let plugins_root = root.join("installed");
    write_plugin_manifest(&source, "cedro-b3", "Old", "CED", 'C');
    fs::write(source.join("payload"), "old").expect("write payload");
    PluginRegistry::install_from_dir(&plugins_root, &source).expect("first install");
    PluginRegistry::set_enabled(&plugins_root, "cedro-b3", false).expect("disable");
    write_plugin_manifest(&source, "cedro-b3", "New", "CED", 'C');
    fs::write(source.join("payload"), "new").expect("write payload");
    (root, source, plugins_root)
}

/// The installed name, payload and on/off state, and no working folder left.
fn installed_is(plugins_root: &Path, name: &str, payload: &str) {
    let registry = PluginRegistry::discover(plugins_root);
    let plugin = registry.get("cedro-b3").expect("installed");
    assert_eq!(plugin.manifest.name, name);
    assert!(!plugin.enabled, "the off switch survives");
    let found = fs::read_to_string(plugin.install_dir.join("payload")).expect("payload");
    assert_eq!(found, payload);
    let folders = fs::read_dir(plugins_root)
        .expect("list")
        .filter(|entry| entry.as_ref().expect("entry").path().is_dir());
    assert_eq!(folders.count(), 1);
}

#[test]
fn reinstalling_replaces_the_files_and_keeps_the_plugin_off() {
    let (_root, source, plugins_root) = installed_and_off("plugins-reinstall");
    let installed = PluginRegistry::install_from_dir(&plugins_root, &source).expect("reinstall");
    assert!(!installed.enabled);
    installed_is(&plugins_root, "New", "new");
}

/// Make `source` fail part of the way through being copied.
#[cfg(unix)]
fn poison(source: &Path) -> impl Sized {
    std::os::unix::fs::symlink("payload", source.join("zz-link")).expect("symlink");
}

/// Make `source` fail part of the way through being copied.
#[cfg(windows)]
fn poison(source: &Path) -> impl Sized {
    use std::os::windows::fs::OpenOptionsExt as _;
    fs::write(source.join("zz-held"), "x").expect("write");
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(source.join("zz-held"))
        .expect("hold")
}

#[test]
fn a_copy_that_fails_leaves_the_installed_plugin_whole_and_says_so() {
    let (_root, source, plugins_root) = installed_and_off("plugins-copy-fails");
    let _held = poison(&source);
    let error =
        PluginRegistry::install_from_dir(&plugins_root, &source).expect_err("the copy fails");
    assert!(error.to_string().contains("kept as it was"), "{error}");
    installed_is(&plugins_root, "Old", "old");
}

/// A plugin still running holds its folder; Windows then refuses the rename.
#[cfg(windows)]
#[test]
fn a_folder_that_cannot_be_moved_aside_is_left_whole() {
    let (_root, source, plugins_root) = installed_and_off("plugins-held");
    let held = fs::File::open(plugins_root.join("cedro-b3").join("payload")).expect("open");
    let error =
        PluginRegistry::install_from_dir(&plugins_root, &source).expect_err("the folder is held");
    assert!(error.to_string().contains("kept as it was"), "{error}");
    drop(held);
    installed_is(&plugins_root, "Old", "old");
}

#[test]
fn a_swap_that_never_finished_is_undone_on_the_next_look() {
    let (_root, _source, plugins_root) = installed_and_off("plugins-interrupted");
    fs::rename(
        plugins_root.join("cedro-b3"),
        plugins_root.join(".cedro-b3.old"),
    )
    .expect("set aside");
    installed_is(&plugins_root, "Old", "old");
}

#[test]
fn an_uninstalled_plugin_does_not_come_back_from_a_leftover() {
    let (_root, _source, plugins_root) = installed_and_off("plugins-leftover");
    write_plugin_manifest(
        &plugins_root.join(".cedro-b3.old"),
        "cedro-b3",
        "Older",
        "CED",
        'C',
    );
    PluginRegistry::uninstall(&plugins_root, "cedro-b3").expect("uninstall");
    assert!(
        PluginRegistry::discover(&plugins_root)
            .installed()
            .is_empty()
    );
}

fn standing(root: &Path) -> Vec<(String, bool)> {
    let registry = PluginRegistry::discover(root);
    let all = registry.installed().iter();
    all.map(|p| (p.manifest.id.clone(), registry.is_on(&p.manifest.id)))
        .collect()
}

#[test]
fn a_program_in_use_stays_on_and_a_new_one_starts_off() {
    let scratch = ScratchDir::new("plugins-baseline");
    let root = scratch.join("plugins");
    write_plugin_manifest(&root.join("used"), "used", "Used", "USE", 'U');
    write_plugin_manifest(&root.join("refused"), "refused", "Refused", "REF", 'R');
    PluginRegistry::set_enabled(&root, "refused", false).expect("switch");

    crate::plugins::take_baseline(&root);
    write_plugin_manifest(&root.join("added"), "added", "Added", "ADD", 'A');
    crate::plugins::take_baseline(&root);

    let expected = [("added", false), ("refused", false), ("used", true)];
    let expected = expected.map(|(id, on)| (id.to_owned(), on));
    assert_eq!(standing(&root), expected);
    let registry = PluginRegistry::discover(&root);
    let notices: Vec<String> = registry.new_programs().collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].starts_with("Added is new here"));

    // An older quantick writes only the switches: the baseline still holds.
    fs::write(root.join(PLUGINS_STATE_FILE), "[enabled]\nused = true\n").expect("rewrite");
    assert!(!PluginRegistry::discover(&root).is_on("added"));

    PluginRegistry::set_enabled(&root, "added", true).expect("turn on");
    assert!(PluginRegistry::discover(&root).is_on("added"));
}

#[test]
fn a_first_start_with_no_plugins_asks_for_every_later_one() {
    let scratch = ScratchDir::new("plugins-baseline-empty");
    let root = scratch.join("plugins");
    crate::plugins::take_baseline(&root);
    write_plugin_manifest(&root.join("added"), "added", "Added", "ADD", 'A');
    assert!(!PluginRegistry::discover(&root).is_on("added"));
}

/// A built-in's switch is its own: no manifest may answer for its id.
#[test]
fn a_manifest_taking_a_built_in_providers_id_is_refused() {
    let root = ScratchDir::new("plugins-reserved-ids");
    let plugins_root = root.join("plugins");
    let feed = "[[feeds]]\nid = \"metatrader\"\nname = \"Mine\"\n";
    for (case, id, feeds) in [("its id", "metatrader", ""), ("a feed id", "mine", feed)] {
        let source = root.join(id);
        write_plugin_manifest(&source, id, "Mine", "MINE", 'M');
        let manifest = source.join(PLUGIN_MANIFEST_FILE);
        let text = fs::read_to_string(&manifest).expect("the manifest");
        fs::write(&manifest, text + feeds).expect("its feeds");

        let refused = PluginRegistry::install_from_dir(&plugins_root, &source)
            .expect_err(case)
            .to_string();
        assert!(refused.contains("'metatrader'"), "{case}: {refused}");

        let registry = PluginRegistry::discover(&root);
        assert!(registry.get(id).is_none(), "{case}");
        let listed = registry.built_in().any(|(one, _)| one.id == "metatrader");
        assert!(listed, "{case}");
        fs::remove_dir_all(&source).expect("the next case");
    }
}

/// A plugin's further feeds are listed and switched under their own ids.
#[test]
fn a_feed_a_plugin_offers_is_listed_and_switched_by_its_own_id() {
    let root = ScratchDir::new("plugins-offered");
    let dir = root.join("binance");
    write_plugin_manifest(&dir, "binance", "Binance", "BIN", 'B');
    let manifest = dir.join(PLUGIN_MANIFEST_FILE);
    let text = fs::read_to_string(&manifest).expect("the manifest");
    let feeds = "[[feeds]]\nid = \"binance\"\nname = \"Spot\"\n\
                 [[feeds]]\nid = \"pair-perp\"\nname = \"Perpetual\"\n\
                 [[feeds]]\nid = \"binance-futures\"\nname = \"Futures\"\n";
    fs::write(&manifest, text + feeds).expect("its feeds");

    let offered = |root: &Path| {
        let registry = PluginRegistry::discover(root);
        let rows = registry.offered().map(|(_, feed, on)| (feed.id, on));
        rows.collect::<Vec<_>>()
    };
    let row = |id: &str, on| (id.to_owned(), on);
    assert_eq!(
        offered(&root),
        [row("pair-perp", true), row("binance-futures", true)]
    );
    PluginRegistry::set_enabled(&root, "pair-perp", false).expect("an offered id switches");
    assert_eq!(
        offered(&root),
        [row("pair-perp", false), row("binance-futures", true)]
    );
    assert!(PluginRegistry::set_enabled(&root, "nobody-offers", false).is_err());
    PluginRegistry::set_enabled(&root, "binance", false).expect("the plugin switches");
    assert!(
        offered(&root).iter().all(|(_, on)| !on),
        "off with its plugin"
    );
}
