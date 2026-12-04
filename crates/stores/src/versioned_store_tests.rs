//! Every versioned store against its golden files: the current version
//! round-trips byte for byte, each older version migrates to the current
//! document, and a file a newer build wrote is left exactly where it is.

use std::path::{Path, PathBuf};

use crate::versioned_store::{Format, guard, notice};

/// One store: its fixture stem, its format (the versions it reads), and a
/// load followed by a save of whatever that load gave.
struct Store {
    stem: &'static str,
    format: Format,
    load_then_save: fn(&Path),
}

/// A store whose own parser reads versions `oldest..=current`.
const fn parser_reads(oldest: u32, current: u32) -> Format {
    Format {
        oldest,
        ..Format::only(current)
    }
}

const STORES: &[Store] = &[
    Store {
        stem: "ui-state",
        format: crate::ui_state::FORMAT,
        load_then_save: |path| {
            crate::ui_state::save(path, &crate::ui_state::load(path));
        },
    },
    Store {
        stem: "footprint-settings",
        format: crate::footprint_config::SETTINGS_FORMAT,
        load_then_save: |path| {
            let preset = path.with_file_name("no-preset.toml");
            crate::footprint_config::save(path, &crate::footprint_config::load(path, &preset));
        },
    },
    Store {
        stem: "bubble-assets",
        format: crate::bubble_assets::FORMAT,
        load_then_save: |path| {
            let _ = crate::bubble_assets::save_to(path, &crate::bubble_assets::load(path).0);
        },
    },
    Store {
        stem: "candle-presets",
        format: crate::candle_presets::FORMAT,
        load_then_save: |path| {
            let _ = crate::candle_presets::CandlePresetStore::load(path).save(path);
        },
    },
    Store {
        stem: "footprint-presets",
        format: crate::footprint_presets::FORMAT,
        load_then_save: |path| crate::footprint_presets::PresetStore::load(path).save(path),
    },
    Store {
        stem: "indicator-presets",
        format: crate::indicator_presets::FORMAT,
        load_then_save: |path| crate::indicator_presets::PresetStore::load(path).save(path),
    },
    Store {
        stem: "indicator-state",
        format: crate::indicator_state::FORMAT,
        load_then_save: |path| {
            crate::indicator_state::save(path, &crate::indicator_state::load(path));
        },
    },
    Store {
        stem: "added-symbols",
        format: crate::symbols_file::FORMAT,
        load_then_save: |path| {
            let _ = crate::symbols_file::save(path, &crate::symbols_file::load(path));
        },
    },
    Store {
        stem: "layouts",
        format: Format::only(quantick_workspace::layout_document::FORMAT_VERSION),
        load_then_save: |path| {
            if let crate::layouts::Loaded::Book(book) = crate::layouts::load(path) {
                crate::layouts::save(path, &book);
            }
        },
    },
    Store {
        stem: "market-settings",
        format: parser_reads(1, quantick_workspace::market_settings::FORMAT_VERSION),
        load_then_save: |path| {
            let settings = crate::market_settings::load(path).unwrap_or_default();
            crate::market_settings::save(path, &settings);
        },
    },
    Store {
        stem: "workspaces",
        format: parser_reads(1, quantick_workspace::workspace_book::FORMAT_VERSION),
        load_then_save: |path| {
            let _ = crate::workspaces::save(path, &crate::workspaces::load(path).0);
        },
    },
];

fn fixture(stem: &str, version: u32) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/versions")
        .join(format!("{stem}-v{version}.toml"))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n")
}

/// `text` at a fresh path for `row`, in a directory of its own.
fn written(row: &str, text: &str) -> PathBuf {
    let path = crate::scratch::thread_dir("versioned-store-golden").join(format!("{row}.toml"));
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn every_supported_version_opens_as_the_current_golden_document() {
    for store in STORES {
        let expected = read(&fixture(store.stem, store.format.current));
        for version in store.format.oldest..=store.format.current {
            let row = format!("{}-v{version}", store.stem);
            let original = read(&fixture(store.stem, version));
            let path = written(&row, &original);
            (store.load_then_save)(&path);
            assert_eq!(read(&path), expected, "{row}: saved as the current golden");
            assert_eq!(notice(&path), None, "{row}: nothing to tell the trader");
        }
    }
}

#[test]
fn a_file_from_a_newer_build_is_never_set_aside_or_written_over() {
    for store in STORES {
        let row = format!("{}-newer", store.stem);
        let current = read(&fixture(store.stem, store.format.current));
        // The first line that is the version key; a header comment may precede it.
        let stamp = format!("\nversion = {}\n", store.format.current);
        let newer = format!("\n{current}").replacen(
            &stamp,
            &format!("\nversion = {}\n", store.format.current + 1),
            1,
        )[1..]
            .to_owned();
        assert_ne!(newer, current, "{row}: the golden names its version");
        let path = written(&row, &newer);

        (store.load_then_save)(&path);

        assert_eq!(
            read(&path),
            newer,
            "{row}: untouched by the load and the save"
        );
        let beside: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with(&row) && *name != format!("{row}.toml"))
            .collect();
        assert!(beside.is_empty(), "{row}: nothing set aside: {beside:?}");
        let notice = notice(&path).unwrap_or_else(|| panic!("{row}: a notice"));
        assert!(
            notice.contains(&format!(
                "a newer quantick wrote it (format version {})",
                store.format.current + 1
            )),
            "{row}: {notice}"
        );
        assert!(guard(&path).is_err(), "{row}: writes to it stay refused");
    }
}
