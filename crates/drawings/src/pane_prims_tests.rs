//! The caret and the placement hint as paint lists: a band from (60, 400) to
//! (900, 500), and a text measure a test can work out by hand.

use quantick_appearance::ResolvedTheme;
use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};

use super::*;
use crate::{ChartPoint, Drawings};

const BAND: PxRect = PxRect::from_min_max(Px::new(60.0, 400.0), Px::new(900.0, 500.0));

fn tool(id: &str) -> DrawingTool {
    DrawingTool::by_id(id).expect("a registered tool")
}

/// One `id` object placed on the price band, coloured as the tool's default.
fn placed(id: &str) -> Drawings<DrawingTool> {
    let mut drawings = Drawings::default();
    assert!(drawings.place_on(tool(id), &DrawingBand::Price, ChartPoint::at(1.0, 0.0)));
    drawings
}

/// The caret that says "your object is off the top of this band" has to be
/// a caret. Clamped to the raw edge, half of it fell outside the band's clip
/// and it read as a smudge — which is worse than nothing, because a smudge
/// is not a direction.
#[test]
fn the_off_band_caret_stays_whole_inside_its_band() {
    let drawings = placed("horizontal-line");
    let object = &drawings.items()[0];
    let ink = format!("{:?}", Ink::Rgba(object.style.color));
    let prim = off_band_caret(BAND, &[Px::new(-500.0, 100.0)], object).expect("a caret");
    assert_eq!(
        format!("{prim:?}"),
        format!("Polygon([[63.0, 401.0], [60.0, 407.0], [66.0, 407.0]], {ink})"),
        "above the band, clamped inside its left edge"
    );
    let prim = off_band_caret(
        BAND,
        &[Px::new(300.0, 600.0), Px::new(500.0, 700.0)],
        object,
    )
    .expect("a caret");
    assert_eq!(
        format!("{prim:?}"),
        format!("Polygon([[400.0, 499.0], [397.0, 493.0], [403.0, 493.0]], {ink})"),
        "below the band, at the anchors' mean x"
    );
}

/// No caret while any anchor is inside the band, for an object with no
/// anchors on screen, or for one that marks only an instant.
#[test]
fn the_off_band_caret_marks_only_an_object_wholly_off_its_band() {
    let drawings = placed("horizontal-line");
    let object = &drawings.items()[0];
    let straddling = [Px::new(300.0, 100.0), Px::new(400.0, 450.0)];
    assert_eq!(off_band_caret(BAND, &straddling, object), None);
    assert_eq!(off_band_caret(BAND, &[], object), None);
    let instant = placed("vertical-line");
    assert_eq!(
        instant.items()[0].band,
        DrawingBand::AllBands,
        "a time-only mark"
    );
    assert_eq!(
        off_band_caret(BAND, &[Px::new(300.0, 100.0)], &instant.items()[0]),
        None
    );
}

/// A pane squeezed to no width still paints its shared drawings; a band that
/// cannot hold the caret gets none.
#[test]
fn a_zero_width_band_gets_no_off_band_caret() {
    let drawings = placed("horizontal-line");
    let band = PxRect::from_min_max(Px::new(2046.1666, 400.0), Px::new(2046.1666, 500.0));
    for y in [100.0, 600.0] {
        let points = [Px::new(300.0, y)];
        assert_eq!(off_band_caret(band, &points, &drawings.items()[0]), None);
    }
}

/// The hint rides 14 points below-right of the cursor, a padded plate around
/// its words; a tool with no words of its own reports its progress.
#[test]
fn the_placement_hint_reads_beside_the_cursor() {
    let theme = ResolvedTheme::bundled_dark();
    let hex = |token| {
        let [r, g, b, a] = theme.color(token).to_array();
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    };
    let (plate, text) = (hex(Token::DrawingReadoutPlate), hex(Token::TextPrimary));
    assert_golden(
        &placement_hint(
            BAND,
            Px::new(100.0, 420.0),
            tool("arrow"),
            1,
            theme,
            &FixedMeasure,
        ),
        &[
            &format!("rect 114,434 139,450 r3 {plate}"),
            &format!("text \"1/2\" 119,437 TopLeft ChartLabel@10 {text}"),
        ],
    );
    // Too close to the right and bottom edges: the chip flips to the
    // cursor's other side on both axes.
    let words = "Move to set the width, click to place";
    assert_golden(
        &placement_hint(
            BAND,
            Px::new(800.0, 490.0),
            tool("parallel-channel"),
            2,
            theme,
            &FixedMeasure,
        ),
        &[
            &format!("rect 591,460 786,476 r3 {plate}"),
            &format!("text {words:?} 596,463 TopLeft ChartLabel@10 {text}"),
        ],
    );
}

/// Nothing before the first anchor, after the last, or for a one-click tool.
#[test]
fn the_placement_hint_waits_for_a_next_click() {
    let theme = ResolvedTheme::bundled_dark();
    let at = Px::new(100.0, 420.0);
    for (id, placed) in [("arrow", 0), ("arrow", 2), ("horizontal-line", 1)] {
        assert!(
            placement_hint(BAND, at, tool(id), placed, theme, &FixedMeasure).is_empty(),
            "{id} with {placed} placed"
        );
    }
}
