use super::*;
use crate::preset_store::Document;
use quantick_chart::style::WickColorMode;

fn path() -> std::path::PathBuf {
    crate::scratch::thread_dir("candle-presets").join(PRESETS_FILE)
}

fn look() -> ChartStyle {
    let mut style = ChartStyle {
        candles: CandlePreset::OutlineOnly.style(),
        ..ChartStyle::default()
    };
    style.candles.wick_color_mode = WickColorMode::Custom;
    style.candles.gap_px = 3.5;
    style.canvas.grid_enabled = false;
    style.canvas.background = [1, 2, 3];
    style.snapshot()
}

#[test]
fn a_saved_look_round_trips_through_disk_whole() {
    let path = path();
    let mut store = CandlePresetStore::default();
    assert_eq!(store.insert("  night  ", look()), Ok("night".to_owned()));
    store
        .insert("day", ChartStyle::default())
        .expect("a fresh name");
    store.save(&path).expect("a writable scratch file");

    let loaded = CandlePresetStore::load(&path);
    assert_eq!(loaded, store);
    assert_eq!(loaded.names().collect::<Vec<_>>(), ["day", "night"]);
    assert_eq!(loaded.get("night"), Some(&look()));
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_missing_or_unusable_file_costs_no_chart_and_is_kept() {
    let path = path();
    std::fs::remove_file(&path).ok();
    assert_eq!(CandlePresetStore::load(&path).names().count(), 0);
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &path,
        |path| assert_eq!(CandlePresetStore::load(path).names().count(), 0),
        |path| CandlePresetStore::default().save(path).unwrap(),
    );
    assert!(validate("version = 99\n").is_err());
    assert!(validate("version = 1\n").is_ok());
}

#[test]
fn a_hand_edited_file_lists_only_names_a_save_would_take() {
    let path = path();
    let mut file = Document {
        version: 1,
        presets: Saved::new(),
    };
    // The same look under its own name, a padded key, a blank key, a
    // built-in's key and an overlong key.
    let overlong = "x".repeat(MAX_NAME_LEN + 1);
    for key in ["night", "  dusk  ", "   ", "Glass", overlong.as_str()] {
        file.presets
            .insert(key.to_owned(), StyleFile::from(&look()));
    }
    std::fs::write(&path, toml::to_string_pretty(&file).unwrap()).unwrap();

    let mut loaded = CandlePresetStore::load(&path);
    assert_eq!(loaded.names().collect::<Vec<_>>(), ["dusk", "night"]);
    assert_eq!(
        loaded.delete(&path, "dusk"),
        Ok(true),
        "a listed name deletes"
    );
    std::fs::remove_file(&path).ok();
}

/// A refused file entry is set aside with its reason, and a later save
/// writes it back as it was read rather than deleting it.
#[test]
fn a_refused_file_entry_survives_the_next_save() {
    let path = crate::scratch::thread_dir("candle-presets-set-aside").join(PRESETS_FILE);
    let mut file = Document {
        version: 1,
        presets: Saved::new(),
    };
    let overlong = "x".repeat(MAX_NAME_LEN + 1);
    for key in ["night", " night ", "   ", "Glass", overlong.as_str()] {
        file.presets
            .insert(key.to_owned(), StyleFile::from(&look()));
    }
    // Past the cap: a full list of valid names plus one more.
    for index in 0..MAX_PRESETS {
        file.presets
            .insert(format!("p{index:02}"), StyleFile::from(&look()));
    }
    std::fs::write(&path, toml::to_string_pretty(&file).unwrap()).unwrap();

    let mut loaded = CandlePresetStore::load(&path);
    assert_eq!(loaded.names().count(), MAX_PRESETS);
    let set_aside: BTreeMap<_, _> = loaded
        .set_aside()
        .map(|(name, why)| (name.to_owned(), why))
        .collect();
    assert_eq!(set_aside.get(" night "), Some(&SetAside::Duplicate));
    assert_eq!(
        set_aside.get("   "),
        Some(&SetAside::Refused(SaveRefusal::BadName))
    );
    assert_eq!(
        set_aside.get("Glass"),
        Some(&SetAside::Refused(SaveRefusal::BuiltInName))
    );
    assert_eq!(
        set_aside.get(&overlong),
        Some(&SetAside::Refused(SaveRefusal::BadName))
    );
    assert_eq!(
        set_aside.get("p23"),
        Some(&SetAside::Refused(SaveRefusal::Full))
    );
    assert_eq!(set_aside.len(), 5, "{set_aside:?}");

    // A delete rewrites the file; every set-aside entry is still in it.
    assert_eq!(loaded.delete(&path, "night"), Ok(true));
    let written: Document<Saved> =
        toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for key in [" night ", "   ", "Glass", overlong.as_str(), "p23"] {
        assert_eq!(
            written.presets.get(key),
            Some(&StyleFile::from(&look())),
            "{key:?} survived the rewrite"
        );
    }
    assert!(!written.presets.contains_key("night"), "the delete landed");
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn a_write_that_fails_undoes_the_change_and_says_so() {
    // A folder where the file should be: the rename onto it fails.
    let path = crate::scratch::thread_dir("candle-presets-unwritable").join(PRESETS_FILE);
    std::fs::create_dir_all(&path).unwrap();
    let mut store = CandlePresetStore::default();
    store.insert("night", look()).unwrap();
    let before = store.clone();

    let saved = store.save_as(&path, "day", ChartStyle::default());
    assert!(
        matches!(saved, Err(PresetError::NotWritten(_))),
        "{saved:?}"
    );
    assert_eq!(store, before, "the save was undone");
    let deleted = store.delete(&path, "night");
    assert!(
        matches!(deleted, Err(PresetError::NotWritten(_))),
        "{deleted:?}"
    );
    assert_eq!(store, before, "the delete was undone");
    assert_eq!(
        store.save_as(&path, "Glass", look()),
        Err(PresetError::Refused(SaveRefusal::BuiltInName.message()))
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn names_are_bounded_unshadowed_and_never_evict() {
    let mut store = CandlePresetStore::default();
    assert_eq!(store.insert("  ", look()), Err(SaveRefusal::BadName));
    assert_eq!(
        store.insert(&"x".repeat(MAX_NAME_LEN + 1), look()),
        Err(SaveRefusal::BadName)
    );
    assert_eq!(store.insert("glass", look()), Err(SaveRefusal::BuiltInName));
    // Counted in characters, as the name field counts them.
    let accented = "\u{e9}".repeat(MAX_NAME_LEN);
    assert!(accented.len() > MAX_NAME_LEN);
    assert_eq!(store.insert(&accented, look()), Ok(accented.clone()));
    assert!(store.remove(&accented));
    for index in 0..MAX_PRESETS {
        store.insert(&format!("p{index}"), look()).unwrap();
    }
    assert_eq!(store.insert("one more", look()), Err(SaveRefusal::Full));
    assert!(
        store.insert("p0", ChartStyle::default()).is_ok(),
        "overwrite"
    );
    assert!(store.remove("p0"));
    assert!(!store.remove("p0"));
}

#[test]
fn a_built_in_keeps_the_canvas_and_a_saved_look_brings_its_own() {
    let mut store = CandlePresetStore::default();
    store.insert("night", look()).unwrap();
    let current = ChartStyle::default();
    let classic = store.resolve("Classic").unwrap().apply_to(&look());
    assert_eq!(classic.candles, CandlePreset::Classic.style());
    assert_eq!(classic.canvas, look().canvas, "the canvas stayed");
    assert_eq!(store.resolve("night").unwrap().apply_to(&current), look());
    assert_eq!(store.resolve("nobody"), None);
    assert_eq!(store.matching(&look()), Some("night"));
    assert_eq!(store.matching(&current), Some("Order flow"));
    let mut own = look();
    own.candles.gap_px = 5.0;
    store.insert("own", own).unwrap();
    assert_eq!(store.matching(&own), Some("own"));
    // A saved look that is a built-in's candles on its canvas: the whole
    // match is the exact one.
    store.insert("day", current).unwrap();
    assert_eq!(store.matching(&current), Some("day"));
}
