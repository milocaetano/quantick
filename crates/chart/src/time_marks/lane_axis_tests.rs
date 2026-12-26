use super::*;
use quantick_engine::civil::{DAY_MS, TzOffset};
use quantick_orderflow::BubbleStyle;
use quantick_orderflow::projection::TapeHorizontalGeometry;

const UTC: TzOffset = TzOffset::new(0);
const GAP: f32 = 8.0;
const WINDOW_W: f32 = 66.0;
const WARNING_W: f32 = 102.0;
const LEFT: f32 = 600.0;
const WIDE: f32 = 600.0;

fn layout(width: f32, window_w: f32, warning_w: Option<f32>) -> LaneAxisLayout {
    LaneAxisLayout::resolve((LEFT, LEFT + width), window_w, warning_w, GAP)
}

/// A layout with no caption up: the window yields to a strip too
/// narrow for it and no warning is up, so every clock label has room.
fn bare(width: f32) -> LaneAxisLayout {
    layout(width, width + 1.0, None)
}

fn geometry(width: f32) -> TapeHorizontalGeometry {
    TapeHorizontalGeometry::resolve(width, 300.0, &BubbleStyle::default())
}

/// The window keeps the *centre*, so it grows by half its width towards
/// the warning and meets it after only half the room. Subtracting the
/// warning once (`naive`) overlaps them outright; subtracting it twice
/// but counting the edge inset as the only gap (`touching`) leaves them
/// legal at zero pixels apart. Both are wrong, and neither shows up at a
/// comfortable width.
#[test]
fn the_window_caption_yields_until_both_fit_a_gap_apart() {
    let naive = WINDOW_W + WARNING_W + GAP;
    let touching = WINDOW_W + 2.0 * WARNING_W + 2.0 * GAP;
    let honest = WINDOW_W + 2.0 * WARNING_W + 4.0 * GAP;
    assert!(
        naive < touching && touching < honest,
        "the bands must exist"
    );
    for (width, warning_w, keeps, row) in [
        (
            (naive + touching) / 2.0,
            Some(WARNING_W),
            false,
            "naive band: the captions would overlap outright",
        ),
        (
            (touching + honest) / 2.0,
            Some(WARNING_W),
            false,
            "touching band: the captions would meet with no gap",
        ),
        (
            honest,
            Some(WARNING_W),
            true,
            "honest: both fit, a gap apart",
        ),
        (
            WINDOW_W,
            None,
            true,
            "no warning: the window alone just fits",
        ),
        (
            WINDOW_W - 1.0,
            None,
            false,
            "no warning: half a word under a tape is no caption",
        ),
    ] {
        let layout = layout(width, WINDOW_W, warning_w);
        assert_eq!(layout.window_x.is_some(), keeps, "{row}");
        assert_eq!(
            layout.warning_x.is_some(),
            warning_w.is_some(),
            "{row}: the warning never yields"
        );
    }
}

#[test]
fn both_captions_keep_their_places_a_gap_apart() {
    let width = WINDOW_W + 2.0 * WARNING_W + 4.0 * GAP;
    let layout = layout(width, WINDOW_W, Some(WARNING_W));
    let (Some(window_x), Some(warning_x)) = (layout.window_x, layout.warning_x) else {
        panic!("both captions fit at the honest width: {layout:?}");
    };
    assert_eq!(
        window_x + WINDOW_W / 2.0,
        LEFT + width / 2.0,
        "the window keeps the strip's centre"
    );
    assert_eq!(
        warning_x + WARNING_W,
        LEFT + width - GAP,
        "the warning ends a gap in from the right end"
    );
    assert!(
        warning_x - (window_x + WINDOW_W) >= GAP,
        "the captions stand {} px apart, closer than the gap they reserve",
        warning_x - (window_x + WINDOW_W)
    );
}

/// The clip decides *which end* of the warning gets cut. Right-aligned,
/// a 40 px strip cuts the head off "no print for 1 min 30 s" and leaves
/// "30 s" in warn colour: ninety seconds of silence read as three.
#[test]
fn a_warning_wider_than_its_strip_starts_hard_left() {
    for (width, expected, row) in [
        (
            WARNING_W + 2.0 * GAP + 1.0,
            LEFT + GAP + 1.0,
            "fits: right-aligned, under the edge the marks should reach",
        ),
        (
            40.0,
            LEFT + GAP,
            "too narrow: hard left, so the clip cuts the tail, never the number",
        ),
    ] {
        assert_eq!(
            layout(width, WINDOW_W, Some(WARNING_W)).warning_x,
            Some(expected),
            "{row}"
        );
    }
}

#[test]
fn the_newest_clock_label_sits_on_the_live_edge() {
    let geometry = geometry(WIDE);
    let end_ms = 36_030_000; // 10:00:30
    let marks = bare(WIDE).tape_clock_marks(end_ms, 30_000, UTC, geometry, geometry.inset_px);
    assert_eq!(
        marks.last(),
        Some(&(LEFT + geometry.x(1.0), "10:00:30".to_owned())),
        "{marks:?}"
    );
}

/// Seeded by the window's start, so a day that turns before the first
/// label painted is still named on it. The window opens at 23:59:59 and
/// a label too wide for one-second steps puts the first at midnight.
#[test]
fn the_first_clock_label_of_a_new_day_names_it() {
    let geometry = geometry(WIDE);
    let label_w = geometry.inset_px.max(20.0);
    let marks = bare(WIDE).tape_clock_marks(DAY_MS + 29_000, 30_000, UTC, geometry, label_w);
    assert_eq!(
        marks.first(),
        Some(&(LEFT + geometry.x(1_000.0 / 30_000.0), "2".to_owned())),
        "midnight names the 2nd, the day the window turned into: {marks:?}"
    );
}

#[test]
fn a_clock_label_never_lands_on_a_caption_or_off_the_strip() {
    let geometry = geometry(WIDE);
    let label_w = geometry.inset_px;
    let captioned = layout(WIDE, WINDOW_W, Some(WARNING_W));
    let (Some(window_x), Some(warning_x)) = (captioned.window_x, captioned.warning_x) else {
        panic!("both captions fit a wide strip: {captioned:?}");
    };
    let clear = captioned.tape_clock_marks(36_030_000, 30_000, UTC, geometry, label_w);
    let all = bare(WIDE).tape_clock_marks(36_030_000, 30_000, UTC, geometry, label_w);
    assert!(
        !clear.is_empty() && clear.len() < all.len(),
        "the captions take some labels and leave others: {clear:?} of {all:?}"
    );
    // The caption's own air included: touching reads as one word.
    let reach = label_w / 2.0 + GAP;
    let overlaps = |x: f32, left: f32, right: f32| x - reach <= right && left <= x + reach;
    for (x, text) in &clear {
        assert!(
            !overlaps(*x, window_x, window_x + WINDOW_W)
                && !overlaps(*x, warning_x, warning_x + WARNING_W),
            "{text} at {x} lands on a caption"
        );
    }
    for (x, text) in &all {
        assert!(
            crate::geometry::label_fits(*x, label_w, LEFT, LEFT + WIDE),
            "{text} at {x} crosses the strip's edge"
        );
    }
}

#[test]
fn the_clock_stays_silent_without_room() {
    for (window_ms, width, label_w, row) in [
        (0, WIDE, 20.0, "an empty window"),
        (
            30_000,
            30.0,
            20.0,
            "a span narrower than one label and its gaps",
        ),
        (30_000, WIDE, 10_000.0, "a label wider than the span"),
        (30_000, WIDE, f32::NAN, "an unmeasurable label"),
    ] {
        let marks =
            bare(width).tape_clock_marks(36_030_000, window_ms, UTC, geometry(width), label_w);
        assert!(marks.is_empty(), "{row}: {marks:?}");
    }
}
