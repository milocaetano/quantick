//! A launch with two plugins installed that no `[[feeds]]` entry names.

use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, parse_config_source};
use quantick_stores::symbols_file::SYMBOLS_FILE;
use std::path::Path;

quantick_test_support::scratch!();

/// The cockpit home of a trader who installed `example-tape`, which offers
/// `AAA1`, and `other-tape`, which offers `BBB1`, and whose added-symbols
/// file lists `feeds`.
pub fn home(name: &str, feeds: &str) -> ScratchDir {
    let home = ScratchDir::new(name);
    for (id, symbol, family) in [
        ("example-tape", "AAA1", "AAA*"),
        ("other-tape", "BBB1", "BBB*"),
    ] {
        let folder = home.join("plugins").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let manifest = format!(
            "schema = 1\nid = \"{id}\"\nname = \"{id}\"\nshort_name = \"EX\"\nchip = \"E\"\n\
             version = \"0.1.0\"\ncapabilities = [\"market_data\"]\ncommand = [\"{id}\"]\n\
             default_symbols = [\"{symbol}\"]\nasset_families = [\"{family}\"]\n"
        );
        std::fs::write(folder.join("plugin.toml"), manifest).unwrap();
    }
    let added = format!("version = 1\n[feeds]\n{feeds}\n");
    std::fs::write(home.join(SYMBOLS_FILE), added).unwrap();
    home
}

/// The shipped config, with `sections` after it, as a launch from `home`
/// loads it.
pub fn launch(home: &Path, sections: &str) -> AppConfig {
    let text = format!("{EMBEDDED_DEFAULT}\n{sections}");
    let source = ConfigSource::Embedded;
    let mut config = parse_config_source(&text, &source, &home.join(SYMBOLS_FILE)).unwrap();
    let installed = config.load_installed_plugins_from_home(Some(home.to_path_buf()));
    assert_eq!(installed.len(), 2, "both plugins are found and valid");
    config
}
