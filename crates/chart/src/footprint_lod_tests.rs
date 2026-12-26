use super::*;
use quantick_chart_interaction::viewport::FLOW_OPENING_PX_PER_BAR;

/// The default floors, as the settings ship them.
const FLOORS: RowFloors = RowFloors::new(4.0, DETAILED_MIN_ROW);

/// One wheel notch: 50 px of scroll at the chart's `SCROLL_ZOOM_PX` of
/// 300 zooms by 2^(50/300).
const WHEEL_STEP: f32 = 1.122_462;

#[test]
fn a_level_is_left_at_the_same_width_it_was_entered() {
    // Zoom in notch by notch from Off to past Detailed, then back out by
    // the same notches: every width must show the same level both ways,
    // or the trader feels the dead band as a wheel that does not reverse.
    let widths: Vec<f32> = (0..30).map(|i| 4.0 * WHEEL_STEP.powi(i)).collect();
    let detailed = DETAILED_FROM_PX;
    let mut memory = LevelMemory::default();
    let mut zoom = |width: f32| memory.resolve(width, 12.0, FLOORS, COMPACT_FROM_PX, detailed);
    let entering: Vec<DetailLevel> = widths.iter().map(|w| zoom(*w)).collect();
    let mut leaving: Vec<DetailLevel> = widths.iter().rev().map(|w| zoom(*w)).collect();
    leaving.reverse();
    assert_eq!(entering.first(), Some(&DetailLevel::Off));
    assert_eq!(entering.last(), Some(&DetailLevel::Detailed));
    assert_eq!(entering, leaving, "widths: {widths:?}");
}

#[test]
fn rows_inside_the_dead_band_do_not_make_width_asymmetric() {
    // Rows that settled inside the band below Detailed's row floor keep
    // the row side at Detailed; zooming out past the width threshold
    // drops the level, and zooming back in must restore it on the same
    // width — the band must not be re-asked of the width step.
    let coarsest = *GROUP_SNAP.last().unwrap() as f32;
    let row = |share: f32| DETAILED_MIN_ROW / coarsest * share;
    let detailed = DETAILED_FROM_PX;
    let mut memory = LevelMemory::default();
    let mut at = |width: f32, share: f32| {
        memory.resolve(width, row(share), FLOORS, COMPACT_FROM_PX, detailed)
    };
    assert_eq!(at(detailed * 1.2, 1.5), DetailLevel::Detailed);
    assert_eq!(at(detailed * 1.2, 0.95), DetailLevel::Detailed);
    assert_eq!(at(detailed * 0.99, 0.95), DetailLevel::Compact);
    assert_eq!(at(detailed * 1.01, 0.95), DetailLevel::Detailed);
    assert_eq!(at(detailed * 0.99, 0.95), DetailLevel::Compact);
}

#[test]
fn entry_widths_stay_ordered_reachable_and_above_the_floor() {
    // A detailed setting under the ladder's floor is answered at the floor.
    let floor = DETAILED_MIN_WIDTH * 2.0;
    let low = detailed_entry_width(floor, DETAILED_MIN_WIDTH * 0.5, 1.0);
    assert!((low - floor).abs() < 1e-3, "{low}");
    // A compact setting past the detailed one is answered at the detailed.
    let compact = compact_entry_width(120.0, 90.0, 1.0);
    assert!((compact - 90.0).abs() < 1e-3, "{compact}");
    // And never past the deepest zoom the scale allows.
    let deepest = crate::viewport::MAX_CANDLE_WIDTH / 2.0;
    let compact = compact_entry_width(160.0, 240.0, 2.0);
    assert!((compact - deepest).abs() < 1e-3, "{compact}");
}

#[test]
fn default_number_floor_keeps_the_constant_floors() {
    // The setting at its default is exactly the old fixed floors, so a
    // trader who never touches it sees the same bars.
    let floors = RowFloors::new(4.0, DETAILED_MIN_ROW);
    assert!((floors.detailed - DETAILED_MIN_ROW).abs() < f32::EPSILON);
    assert!((floors.compact - COMPACT_MIN_ROW).abs() < f32::EPSILON);
    assert!((floors.for_level(DetailLevel::Profile) - 4.0).abs() < f32::EPSILON);
}

#[test]
fn a_finer_number_floor_splits_rows_at_the_same_row_height() {
    // Same 9 px per tick: the default floor merges two ticks per row, a
    // 9 px floor gives each tick its own row - twice the rows on screen.
    let coarse = RowFloors::new(4.0, DETAILED_MIN_ROW);
    let fine = RowFloors::new(4.0, 9.0);
    for level in [DetailLevel::Detailed, DetailLevel::Compact] {
        assert_eq!(display_multiple(9.0, coarse.for_level(level)), Some(2));
        assert_eq!(display_multiple(9.0, fine.for_level(level)), Some(1));
    }
    // And the level itself arrives at a shorter row.
    let rows = DETAILED_MIN_ROW / *GROUP_SNAP.last().unwrap() as f32 * 0.8;
    let at = |floors| level_for(f32::INFINITY, rows, floors, 0.0, 0.0);
    assert_eq!(at(coarse), DetailLevel::Profile);
    assert_eq!(at(fine), DetailLevel::Detailed);
}

#[test]
fn merged_rows_name_the_stretch_that_splits_them() {
    // 6 px rows under a 12 px floor merge two at a time; the hint names
    // the stretch past the dead band, and at exactly that stretch the
    // held multiple lets go - one notch short, it still holds.
    let mut memory = LevelMemory::default();
    assert_eq!(memory.resolve_multiple(6.0, 12.0), Some(2));
    let taller = height_to_split(Some(2), 6.0, 12.0).unwrap();
    assert!((taller - 2.3).abs() < 1e-4, "{taller}");
    assert_eq!(memory.resolve_multiple(6.0 * 2.0, 12.0), Some(2));
    assert_eq!(memory.resolve_multiple(6.0 * taller, 12.0), Some(1));
    // Not merged, or nothing to measure: no hint.
    assert_eq!(height_to_split(Some(1), 6.0, 12.0), None);
    assert_eq!(height_to_split(Some(2), 0.0, 12.0), None);
    // A held merge inside the dead band still names a stretch.
    assert!(height_to_split(Some(2), 12.5, 12.0).is_some());
}

#[test]
fn the_split_hint_only_names_a_reachable_stretch() {
    // The coarsest-snap fallback has no honest answer.
    assert_eq!(height_to_split(None, 0.0001, 12.0), None);
    // A stretch past the bound is not a nudge the hint should promise.
    let past = 12.0 * LEVEL_HYSTERESIS / (MAX_SPLIT_HINT_STRETCH + 1.0);
    assert_eq!(height_to_split(Some(20), past, 12.0), None);
    let within = 12.0 * LEVEL_HYSTERESIS / (MAX_SPLIT_HINT_STRETCH - 1.0);
    assert!(height_to_split(Some(2), within, 12.0).is_some());
}

#[test]
fn a_wide_detail_scale_holds_back_everything_but_the_poc() {
    // At scale 6 the profile and the numbers wait for six times the
    // width; the POC dot arrives at its own floor.
    let scale = 6.0;
    let compact = compact_entry_width(COMPACT_FROM_PX, DETAILED_FROM_PX, scale);
    let detailed = detailed_entry_width(DETAILED_MIN_WIDTH, DETAILED_FROM_PX, scale);
    let at = |width: f32| {
        let scaled = level_for(width / scale, 12.0, FLOORS, compact, detailed);
        with_poc_floor(scaled, width)
    };
    assert_eq!(at(MARKS_MIN_WIDTH - 1.0), DetailLevel::Off);
    assert_eq!(at(MARKS_MIN_WIDTH), DetailLevel::Marks);
    let opening = at(FLOW_OPENING_PX_PER_BAR);
    assert_eq!(opening, DetailLevel::Marks, "a new order-flow pane");
    assert_eq!(at(PROFILE_MIN_WIDTH * scale - 1.0), DetailLevel::Marks);
    assert_eq!(at(PROFILE_MIN_WIDTH * scale), DetailLevel::Profile);
    assert_eq!(at(compact * scale + 0.01), DetailLevel::Compact);
    // A tight scale earns more than the raw width; the floor never lowers it.
    assert_eq!(with_poc_floor(DetailLevel::Marks, 1.0), DetailLevel::Marks);
}

#[test]
fn a_wide_detail_scale_caps_every_entry_at_the_deepest_zoom() {
    // A style whose entry is past the deepest zoom at a wide scale is
    // answered at that zoom: on screen that is the full ceiling, wider
    // than the text needs, so the style stays reachable and legible.
    let scale = 6.0;
    let typographic = 120.0;
    let entry = detailed_entry_width(typographic, DETAILED_FROM_PX, scale);
    let deepest = crate::viewport::MAX_CANDLE_WIDTH / scale;
    assert!((entry - deepest).abs() < 1e-3, "{entry}");
    assert!(entry * scale >= typographic, "{entry}");
}

#[test]
fn display_multiple_snaps_to_round_row_groups() {
    assert_eq!(display_multiple(12.0, 11.0), Some(1));
    assert_eq!(display_multiple(6.0, 11.0), Some(2));
    assert_eq!(display_multiple(1.0, 11.0), Some(20));
    assert_eq!(display_multiple(0.1, 11.0), Some(200));
    assert_eq!(display_multiple(0.1, 4.0), Some(50));
    // The fallback-grid regression: a 0.01 capture grid on an index
    // future leaves base rows at ~0.026 px — the ladder must still
    // reach a drawable row instead of locking the level at Marks.
    assert_eq!(display_multiple(0.026, 4.0), Some(200));
    assert_eq!(display_multiple(0.026, 12.0), Some(500));
    assert_eq!(display_multiple(0.0001, 12.0), None);
}
