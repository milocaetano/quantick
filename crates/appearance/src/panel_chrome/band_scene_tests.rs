//! Golden paint lists of a section band, its fold triangle and the rules,
//! one line per prim as its `Debug` reads. Text is measured by a fake that
//! sets each character half an em wide and a line one em tall.
use super::*;

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size / 2.0, size]
    }
}

#[track_caller]
fn golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual: Vec<String> = prims.iter().map(|prim| format!("{prim:?}")).collect();
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

const BAND_RECT: [f32; 4] = [10.0, 20.0, 310.0, 44.5];

fn shown(openness: f32, hovered: bool, dark: bool) -> BandState {
    BandState {
        openness,
        hovered,
        dark,
        icon_gap: 4.0,
    }
}

#[test]
fn a_band_is_as_tall_as_its_title_and_its_padding() {
    assert_eq!(band_height("Bubbles", &FixedMeasure), 24.5);
}

#[test]
fn an_open_band_squares_its_foot_and_points_its_triangle_down() {
    golden(
        &band(
            BAND_RECT,
            ("Bubbles", "ON · 3"),
            shown(1.0, false, false),
            &FixedMeasure,
        ),
        &[
            "CornerRect([10.0, 20.0, 310.0, 44.5], [3.0, 3.0, 0.0, 0.0], Token(PanelBand, 1.0))",
            "Polygon([[18.0, 27.75], [27.0, 27.75], [22.5, 36.75]], Token(PanelPlateInk, 1.0))",
            "Text(TextRun { at: [31.0, 32.25], text: \"Bubbles\", ink: Token(PanelPlateInk, 1.0), align: Left, font: Body, size: 12.5 })",
            "FittedText(TextRun { at: [302.0, 32.25], text: \"ON · 3\", ink: Token(PanelBandState, 1.0), align: Right, font: Monospace, size: 11.0 }, 219.25)",
        ],
    );
}

#[test]
fn a_shut_band_rounds_its_foot_and_points_its_triangle_right() {
    golden(
        &band(
            BAND_RECT,
            ("Bubbles", "ON · 3"),
            shown(0.0, true, true),
            &FixedMeasure,
        ),
        &[
            "CornerRect([10.0, 20.0, 310.0, 44.5], [3.0, 3.0, 3.0, 3.0], Token(LedgerSessionEdge, 1.0))",
            "Polygon([[18.0, 36.75], [18.0, 27.75], [27.0, 32.25]], Token(PanelPlateInk, 1.0))",
            "Text(TextRun { at: [31.0, 32.25], text: \"Bubbles\", ink: Token(PanelPlateInk, 1.0), align: Left, font: Body, size: 12.5 })",
            "FittedText(TextRun { at: [302.0, 32.25], text: \"ON · 3\", ink: Token(PanelPlateInk, 1.0), align: Right, font: Monospace, size: 11.0 }, 219.25)",
        ],
    );
}

/// The state words get the room the title leaves, less the gap; with none
/// left they are not drawn at all.
#[test]
fn state_words_fit_the_room_the_title_leaves() {
    let fitted = |rect: [f32; 4]| {
        band(
            rect,
            ("Bubbles", "ON · 3"),
            shown(1.0, false, false),
            &FixedMeasure,
        )
        .into_iter()
        .find_map(|prim| match prim {
            ScenePrim::FittedText(_, room) => Some(room),
            _ => None,
        })
    };
    // Title from 31 to 74.75, gap 8, pad 8.
    assert_eq!(fitted([10.0, 20.0, 200.0, 44.5]), Some(109.25));
    assert_eq!(fitted([10.0, 20.0, 90.75, 44.5]), None);
}

#[test]
fn the_triangle_turns_through_its_fold() {
    golden(
        &[fold_triangle([0.0, 0.0], 0.5, Token::TextPrimary.into())],
        &[
            "Polygon([[-6.3639607, 0.0], [0.0, -6.3639607], [3.1819804, 3.1819804]], Token(TextPrimary, 1.0))",
        ],
    );
}

#[test]
fn a_rule_sits_one_rule_under_its_line() {
    golden(
        &[rule([4.0, 96.0], 30.0, super::super::CAPTION_RULE)],
        &[
            "Segment([[4.0, 31.0], [96.0, 31.0]], Stroke { width: 1.0, ink: Token(PanelCaptionRule, 1.0) })",
        ],
    );
}
