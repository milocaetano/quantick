use super::*;

/// A scratch store per test thread, as the window's own `cfg!(test)`
/// path used to give.
fn default_path() -> std::path::PathBuf {
    crate::scratch::thread_dir("footprint-presets").join(PRESETS_FILE)
}
use crate::footprint_config::FootprintStyle;
use rust_decimal::Decimal;

fn stance(ratio: i64, numbers: bool) -> FootprintConfig {
    FootprintConfig {
        imbalance_ratio: Decimal::from(ratio),
        show_numbers: numbers,
        style: FootprintStyle::Split,
        ..FootprintConfig::default()
    }
}

#[test]
fn presets_round_trip_through_disk() {
    let path = default_path();
    let mut store = PresetStore::default();
    assert!(store.insert("scalp", stance(4, false)));
    assert!(store.insert("swing", stance(2, true)));
    store.save(&path).unwrap();

    let loaded = PresetStore::load(&path);
    assert_eq!(loaded.names().collect::<Vec<_>>(), ["scalp", "swing"]);
    assert_eq!(loaded.get("scalp"), Some(&stance(4, false)));
    assert_eq!(loaded.get("swing"), Some(&stance(2, true)));
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_missing_or_unusable_file_costs_no_chart_and_is_kept() {
    assert_eq!(PresetStore::load(&default_path()).names().count(), 0);
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &default_path(),
        |path| assert_eq!(PresetStore::load(path).names().count(), 0),
        |path| PresetStore::default().save(path).unwrap(),
    );
}
