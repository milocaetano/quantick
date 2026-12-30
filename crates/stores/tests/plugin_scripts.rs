//! A plugin that is a folder of scripts. Alone in its process: the plugins
//! root a launch loaded from is the process's own.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, parse_config_source};
use quantick_stores::plugins::PluginRegistry;
use quantick_stores::script_library::{
    LoadedScript, ScriptLibrary, ScriptLibraryPort, ScriptOrigin,
};

quantick_test_support::scratch!();

const INDICATOR: &str = r#"indicator("Twice"); plot(close * 2);"#;

fn manifest(id: &str, schema: u32) -> String {
    format!(
        "schema = {schema}\nid = \"{id}\"\nname = \"Pack\"\nshort_name = \"PCK\"\n\
         chip = \"P\"\nversion = \"1.0.0\"\ncapabilities = [\"scripts\"]\n"
    )
}

fn folder(plugins: &Path, id: &str, schema: u32, scripts: &[&str]) -> PathBuf {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.toml"), manifest(id, schema)).unwrap();
    for script in scripts {
        std::fs::write(dir.join(script), INDICATOR).unwrap();
    }
    dir
}

fn plugin_names(library: &ScriptLibrary) -> Vec<&str> {
    (library.entries().iter())
        .filter(|entry| matches!(entry.origin, ScriptOrigin::Plugin(_)))
        .map(|entry| entry.name.as_str())
        .collect()
}

fn config() -> AppConfig {
    let no_additions = Path::new("no-added-symbols.toml");
    parse_config_source(EMBEDDED_DEFAULT, &ConfigSource::Embedded, no_additions).unwrap()
}

#[test]
fn a_folder_of_scripts_is_listed_read_only_and_needs_no_restart() {
    let home = ScratchDir::new("plugin-scripts");
    let plugins = home.join("plugins");
    let pack = folder(&plugins, "pack", 1, &["b.js", "a.js"]);
    std::fs::write(pack.join("README.md"), "not a script").unwrap();
    folder(&plugins, "newer", 2, &["c.js"]);

    let programs = config().load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert!(programs.is_empty(), "a folder of scripts starts nothing");

    let own = home.join("indicators");
    let mut library = ScriptLibrary::open(&own);
    assert_eq!(plugin_names(&library), ["pack/a.js", "pack/b.js"]);
    let problems = PluginRegistry::discover(&plugins).problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("Plugin folder newer was not loaded: "),
        "{problems:?}"
    );

    // Read when asked, never written; an edit goes to a copy of one's own.
    let mut document = ScriptLibraryPort::read(&library, "pack/a.js").unwrap();
    assert!(document.read_only);
    assert_eq!(document.source, INDICATOR);
    document.source = "indicator(\"Mine\");".to_owned();
    document.read_only = false;
    assert!(library.save(&document).is_err());
    assert!(library.write("pack/a.js", &document.source, true).is_err());
    let copy = library.copy("pack/a.js", "a-copy.js").unwrap();
    assert!(!copy.read_only);
    assert!(own.join("a-copy.js").is_file());
    assert_eq!(
        std::fs::read_to_string(pack.join("a.js")).unwrap(),
        INDICATOR
    );

    // A folder dropped in later joins, moving no entry already listed.
    let before = library.entries().to_vec();
    folder(&plugins, "another", 1, &["d.js"]);
    library.refresh_plugins();
    assert_eq!(library.entries()[..before.len()], before[..]);
    assert_eq!(library.entries().len(), before.len() + 1);
    assert!(matches!(
        library.load("another/d.js"),
        LoadedScript::Read { .. }
    ));

    // Switched off or removed, it is listed no more.
    PluginRegistry::set_enabled(&plugins, "another", false).unwrap();
    std::fs::remove_dir_all(&pack).unwrap();
    assert!(plugin_names(&ScriptLibrary::scan_dir(&own)).is_empty());
}
