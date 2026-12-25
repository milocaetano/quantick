use super::*;
use std::path::PathBuf;

/// The two level-entry widths default to where zooming in used to gain
/// each level, and a hand-edit outside their bounds is clamped back.
#[test]
fn level_entry_widths_default_to_the_old_zoom_in_points_and_clamp() {
    let defaults = FootprintConfig::default();
    let old_entry = |floor: f32| floor * quantick_chart::footprint_lod::LEVEL_ENTRY_MARGIN;
    assert_eq!(
        defaults.compact_from_px,
        old_entry(quantick_chart::footprint_lod::COMPACT_MIN_WIDTH)
    );
    assert_eq!(
        defaults.detailed_from_px,
        old_entry(quantick_chart::footprint_lod::DETAILED_MIN_WIDTH)
    );
    let config =
        resolve(toml::from_str("compact_from_px = 1.0\ndetailed_from_px = 9000.0").unwrap());
    assert_eq!(config.compact_from_px, *COMPACT_FROM_PX_RANGE.start());
    assert_eq!(config.detailed_from_px, *DETAILED_FROM_PX_RANGE.end());
    let config = resolve(toml::from_str("compact_from_px = 50.0").unwrap());
    assert_eq!(config.compact_from_px, 50.0);
    assert_eq!(config.detailed_from_px, defaults.detailed_from_px);
    // Compact never starts past Detailed.
    let config =
        resolve(toml::from_str("compact_from_px = 120.0\ndetailed_from_px = 90.0").unwrap());
    assert_eq!(config.compact_from_px, 120.0);
    assert_eq!(config.effective_compact_from_px(), 90.0);
    assert_eq!(config.detailed_from_px, 90.0);
}

/// The number-row floor defaults to the fixed floor it replaced (same
/// bars for a trader who never touches it) and a hand-edit is clamped.
#[test]
fn number_row_floor_defaults_to_the_old_floor_and_clamps() {
    let defaults = FootprintConfig::default();
    assert_eq!(
        defaults.row_floors(),
        quantick_chart::footprint_lod::RowFloors::new(
            defaults.profile_row_px,
            quantick_chart::footprint_lod::DETAILED_MIN_ROW
        )
    );
    assert_eq!(
        defaults.row_floors().compact,
        quantick_chart::footprint_lod::COMPACT_MIN_ROW
    );
    let config = resolve(toml::from_str("number_row_px = 2.0").unwrap());
    assert_eq!(config.number_row_px, *NUMBER_ROW_PX_RANGE.start());
    let config = resolve(toml::from_str("number_row_px = 99.0").unwrap());
    assert_eq!(config.number_row_px, *NUMBER_ROW_PX_RANGE.end());
    let config = resolve(toml::from_str("number_row_px = 9.5").unwrap());
    assert_eq!(config.number_row_px, 9.5);
    assert_eq!(config.row_floors().compact, 8.5);
    // The detail scale reaches 6 and is clamped there.
    assert_eq!(*DETAIL_SCALE_RANGE.end(), 6.0);
    let config = resolve(toml::from_str("detail_scale = 9.0").unwrap());
    assert_eq!(config.detail_scale, 6.0);
}

/// The settings slider, the chart and the snapshot read one Compact
/// entry: the slider's range stops at Detailed, a Detailed below Compact
/// orders the entry the chart uses under it, and the stored value - what
/// the saved file keeps - is the trader's own, so raising Detailed again
/// restores it.
#[test]
fn compact_entry_stays_under_detailed_in_the_slider_and_the_store() {
    let mut config = FootprintConfig {
        compact_from_px: 100.0,
        detailed_from_px: 150.0,
        ..FootprintConfig::default()
    };
    assert_eq!(*config.compact_from_px_range().end(), 150.0);
    config.detailed_from_px = 80.0;
    assert_eq!(config.effective_compact_from_px(), 80.0);
    assert_eq!(*config.compact_from_px_range().end(), 80.0);
    assert_eq!(config.compact_entry_width(), 80.0);
    let reloaded = resolve(to_file(&config));
    assert_eq!(reloaded.compact_from_px, 100.0);
    assert_eq!(reloaded.effective_compact_from_px(), 80.0);
    config.detailed_from_px = 200.0;
    assert_eq!(config.effective_compact_from_px(), 100.0);
    assert_eq!(
        *config.compact_from_px_range().end(),
        *COMPACT_FROM_PX_RANGE.end()
    );
}

/// Typing "100" into Detailed's value box applies "1" and "10" first,
/// both clamped under Compact; dragging Detailed below Compact and back
/// does the same. Neither transient value loses Compact - not in the
/// store, not in a file saved mid-edit.
#[test]
fn a_transient_detailed_value_never_loses_compact() {
    let mut config = FootprintConfig {
        compact_from_px: 90.0,
        detailed_from_px: 120.0,
        ..FootprintConfig::default()
    };
    let detailed_start = *DETAILED_FROM_PX_RANGE.start();
    for typed in [1.0_f32, 10.0, 100.0] {
        config.detailed_from_px = typed.clamp(detailed_start, *DETAILED_FROM_PX_RANGE.end());
        assert_eq!(resolve(to_file(&config)).compact_from_px, 90.0);
    }
    assert_eq!(config.detailed_from_px, 100.0);
    assert_eq!(config.compact_from_px, 90.0);
    assert_eq!(config.effective_compact_from_px(), 90.0);
    // Dragged below Compact: the chart's entry follows Detailed down...
    config.detailed_from_px = detailed_start;
    assert_eq!(config.effective_compact_from_px(), detailed_start);
    // ...and comes back with it.
    config.detailed_from_px = 120.0;
    assert_eq!(config.compact_from_px, 90.0);
    assert_eq!(config.effective_compact_from_px(), 90.0);
}

/// The Detailed slider starts on a whole pixel, so dragging it in
/// one-pixel steps never yields fractional widths like 69.06.
#[test]
fn detailed_slider_range_starts_on_a_whole_pixel() {
    let start = *DETAILED_FROM_PX_RANGE.start();
    assert_eq!(start.fract(), 0.0);
    assert!(start >= quantick_chart::footprint_lod::DETAILED_MIN_WIDTH);
}

/// A scratch settings file per test thread, as the window's own
/// `cfg!(test)` path used to give.
fn settings_path() -> PathBuf {
    crate::scratch::thread_dir("footprint-settings").join(SETTINGS_FILE)
}

/// A preset file that is not there, so the settings overlay the defaults.
fn no_preset() -> PathBuf {
    crate::scratch::thread_dir("footprint-settings").join("no-preset.toml")
}
use std::str::FromStr as _;

#[test]
fn absent_knobs_keep_their_defaults() {
    let config = resolve(toml::from_str("imbalance_ratio = 4.0").unwrap());
    assert_eq!(config.imbalance_ratio, Decimal::from(4));
    assert_eq!(
        config,
        FootprintConfig {
            imbalance_ratio: Decimal::from(4),
            ..FootprintConfig::default()
        }
    );
}

#[test]
fn a_pinned_min_qty_overrides_the_adaptive_floor() {
    let config = resolve(toml::from_str("imbalance_min_qty = 20.0").unwrap());
    assert_eq!(
        config.imbalance_min_qty,
        Some(Decimal::from_str("20").unwrap())
    );
    assert_eq!(FootprintConfig::default().imbalance_min_qty, None);
}

#[test]
fn meaning_breaking_values_are_refused() {
    let config = resolve(
        toml::from_str("imbalance_ratio = 0.5\nstacked_count = 1\nimbalance_min_qty = -5.0")
            .unwrap(),
    );
    assert_eq!(config, FootprintConfig::default());
}

/// The split look is the default; the ladder round-trips as a choice;
/// an unknown style token from a newer build keeps the default.
/// The numbers switch off and on through the file like every other
/// knob, and an absent entry keeps them on.
#[test]
fn the_number_switches_round_trip_and_default_on() {
    assert!(FootprintConfig::default().show_numbers);
    assert!(FootprintConfig::default().show_delta_totals);
    let config =
        resolve(toml::from_str("show_numbers = false\nshow_delta_totals = false").unwrap());
    assert!(!config.show_numbers);
    assert!(!config.show_delta_totals);
}

#[test]
fn style_defaults_to_split_and_round_trips() {
    assert_eq!(FootprintConfig::default().style, FootprintStyle::Split);
    let config = resolve(toml::from_str("style = \"ladder\"").unwrap());
    assert_eq!(config.style, FootprintStyle::Ladder);
    let config = resolve(toml::from_str("style = \"from_the_future\"").unwrap());
    assert_eq!(config.style, FootprintStyle::Split);
}

/// In-app edits round-trip through disk and win over the preset file's
/// defaults on the next load.
#[test]
fn saved_settings_round_trip_and_overlay_the_preset() {
    let path = settings_path();
    let edited = FootprintConfig {
        style: FootprintStyle::Ladder,
        imbalance_ratio: Decimal::from(5),
        imbalance_min_qty: Some(Decimal::from(40)),
        stacked_count: 4,
        profile_row_px: 2.5,
        number_row_px: 9.0,
        detail_scale: 5.5,
        compact_from_px: 30.0,
        detailed_from_px: 90.0,
        show_poc: false,
        extreme_ratio_badge: false,
        badge_min_ratio: Decimal::from(3),
        show_numbers: false,
        show_delta_totals: false,
        cluster_show_total: false,
        cluster_bevel: false,
    };
    save(&path, &edited).unwrap();
    assert_eq!(load(&path, &no_preset()), edited);
    std::fs::remove_file(&path).ok();
}

/// A missing settings file keeps the preset resolution; an unusable one
/// degrades to it instead of failing, and is kept through the next save.
#[test]
fn settings_degrade_to_the_preset_and_an_unusable_file_is_kept() {
    let path = settings_path();
    assert_eq!(load(&path, &no_preset()), FootprintConfig::default());
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &path,
        |path| assert_eq!(load(path, &no_preset()), FootprintConfig::default()),
        |path| save(path, &FootprintConfig::default()).unwrap(),
    );
}

/// The saved file still refuses meaning-breaking values on the way back
/// in — hand-edits to the settings file get the same guard the preset
/// has.
#[test]
fn saved_settings_are_validated_on_load() {
    let path = settings_path();
    std::fs::write(
        &path,
        "version = 2\n[config]\nimbalance_ratio = 0.2\nstacked_count = 1\nshow_poc = true\nextreme_ratio_badge = true\n",
    )
    .unwrap();
    assert_eq!(load(&path, &no_preset()), FootprintConfig::default());
    std::fs::remove_file(&path).ok();
}
