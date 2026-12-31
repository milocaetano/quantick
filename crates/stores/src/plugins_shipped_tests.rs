//! What a shipped plugin is on its first start, and who wins over it.

use std::fs;
use std::path::Path;

use crate::plugins::{PLUGIN_MANIFEST_FILE, PluginRegistry};
use crate::scratch::ScratchDir;

fn program(root: &Path, id: &str, version: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).expect("make the plugin folder");
    let manifest = format!(
        "schema = 1\nid = \"{id}\"\nname = \"{id}\"\nshort_name = \"S\"\nchip = \"S\"\n\
         version = \"{version}\"\ncapabilities = [\"market_data\"]\ncommand = [\"{id}\"]\n\
         single_connection = true\nbridged = false\ndefault_symbols = []\n"
    );
    fs::write(dir.join(PLUGIN_MANIFEST_FILE), manifest).expect("write the manifest");
}

#[test]
fn a_shipped_program_is_on_until_switched_off_and_the_users_folder_wins() {
    let home = ScratchDir::new("plugins-shipped-home");
    let app = ScratchDir::new("plugins-shipped-app");
    let (user, shipped) = (home.join("plugins"), app.join("plugins"));
    program(&shipped, "venue", "1.0.0");
    let seen = |user: &Path| PluginRegistry::discover_with(user, Some(&shipped));
    // The baseline an ordinary start writes, with nothing of the user's.
    super::programs::take_baseline(&user);

    let first = seen(&user);
    assert!(first.get("venue").expect("shipped is listed").enabled);
    assert_eq!(first.new_programs().count(), 0, "a shipped one is not new");

    // Switched off, it stays off over an upgrade.
    let mut state = super::PluginsStateFile::default();
    state.enabled.insert("venue".to_owned(), false);
    super::save_state_file(&user, &state).expect("save the switch");
    program(&shipped, "venue", "2.0.0");
    let upgraded = seen(&user);
    let venue = upgraded.get("venue").expect("still listed");
    assert_eq!(
        (venue.manifest.version.as_str(), venue.enabled),
        ("2.0.0", false)
    );

    // The user's own folder of the same id is the one used.
    program(&user, "venue", "9.0.0");
    let own = seen(&user);
    assert_eq!(own.installed().len(), 1);
    assert_eq!(own.installed()[0].manifest.version, "9.0.0");
    assert!(own.diagnostics().is_empty(), "no duplicate is reported");

    // A new program of the user's own still starts off.
    program(&user, "other", "1.0.0");
    assert!(!seen(&user).get("other").expect("listed").enabled);
}

#[test]
fn with_no_data_folder_what_ships_still_loads_and_is_on() {
    let app = ScratchDir::new("plugins-shipped-alone");
    program(&app, "venue", "1.0.0");
    let alone = PluginRegistry::shipped_in(Some(&app));
    assert_eq!(alone.enabled_manifests().len(), 1);
}
