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
            let _ = crate::ui_state::save(path, &crate::ui_state::load(path));
        },
    },
    Store {
        stem: "footprint-settings",
        format: crate::footprint_config::SETTINGS_FORMAT,
        load_then_save: |path| {
            let preset = path.with_file_name("no-preset.toml");
            let _ =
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
        load_then_save: |path| {
            let _ = crate::footprint_presets::PresetStore::load(path).save(path);
        },
    },
    Store {
        stem: "indicator-presets",
        format: crate::indicator_presets::FORMAT,
        load_then_save: |path| {
            let _ = crate::indicator_presets::PresetStore::load(path).save(path);
        },
    },
    Store {
        stem: "indicator-state",
        format: crate::indicator_state::FORMAT,
        load_then_save: |path| {
            let _ = crate::indicator_state::save(path, &crate::indicator_state::load(path));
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
                let _ = crate::layouts::save(path, &book);
            }
        },
    },
    Store {
        stem: "market-settings",
        format: parser_reads(1, quantick_workspace::market_settings::FORMAT_VERSION),
        load_then_save: |path| {
            let settings = crate::market_settings::load(path).unwrap_or_default();
            let _ = crate::market_settings::save(path, &settings);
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
fn an_empty_preset_file_keeps_its_bytes() {
    for (stem, empty) in [
        ("candle-presets", "version = 1\n\n[presets]\n"),
        ("footprint-presets", "version = 1\n\n[presets]\n"),
        ("indicator-presets", "version = 1\npresets = []\n"),
    ] {
        let store = STORES.iter().find(|store| store.stem == stem).unwrap();
        let path = written(&format!("{stem}-empty"), empty);
        (store.load_then_save)(&path);
        assert_eq!(read(&path), empty, "{stem}");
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

/// Whether `code` declares a store format version: a `…VERSION…: u32`
/// constant or a [`Format`].
fn declares_a_version(code: &str) -> bool {
    code.contains("versioned_store::Format")
        || code.contains(": Format =")
        || code.lines().any(|line| {
            let line = line.trim_start();
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            line.strip_prefix("const ")
                .and_then(|rest| rest.split_once(':'))
                .is_some_and(|(name, ty)| {
                    name.contains("VERSION") && ty.trim_start().starts_with("u32")
                })
        })
}

/// Every store module that declares a format version loads through
/// [`crate::versioned_store`]: it parses with `parse_versioned`, so an older
/// file migrates and a newer one is refused, and opens with `open`, so an
/// unusable file is set aside rather than written over.
#[test]
fn every_store_declaring_a_format_version_loads_through_the_versioned_store() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![src.clone()];
    let mut declaring = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().map(Result::unwrap) {
            let path = entry.path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "versioned_store.rs"
            {
                continue;
            }
            let text = read(&path);
            // Production code ends where the first inline test module starts.
            let code = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
            if !declares_a_version(code) {
                continue;
            }
            let module = path.strip_prefix(&src).unwrap().display().to_string();
            for call in ["versioned_store::parse_versioned", "versioned_store::open("] {
                assert!(
                    code.contains(call),
                    "{module} declares a format version but never calls `{call}`: load it \
                     through crate::versioned_store"
                );
            }
            declaring.push(module);
        }
    }
    assert!(
        declaring.iter().any(|module| module == "ui_state.rs"),
        "the scan sees the stores that declare a version: {declaring:?}"
    );
}
