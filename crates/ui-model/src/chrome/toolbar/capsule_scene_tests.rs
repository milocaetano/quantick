//! Golden paint lists of the capsule chain over fixed boxes: every number
//! pinned as written.
use quantick_appearance::PremultipliedRgba;

use super::*;

/// The name button: 120 points wide at (10, 2), 28 tall.
const NAME: [f32; 4] = [10.0, 2.0, 130.0, 30.0];

fn rgba(rgba: [u8; 4]) -> Ink {
    PremultipliedRgba::from_premultiplied(rgba).into()
}

#[test]
fn a_button_is_its_face_and_edge_in_one_rounded_shape() {
    let edge = Stroke {
        width: 1.0,
        ink: rgba([1, 2, 3, 255]),
    };
    assert_eq!(
        button(NAME, Token::Control.into(), edge),
        ScenePrim::Plate(NAME, [4.0; 4], Token::Control.into(), Some(edge))
    );
}

/// The link sits on the whole point nearest its box's middle.
#[test]
fn a_link_crosses_its_box_on_a_whole_point() {
    let ink = rgba([9, 9, 9, 255]);
    let line = Stroke { width: 2.0, ink };
    assert_eq!(
        link([130.0, 2.0, 138.0, 30.0], ink),
        ScenePrim::Segment([[130.0, 16.0], [138.0, 16.0]], line)
    );
    assert_eq!(
        link([130.0, 2.5, 138.0, 30.0], ink),
        ScenePrim::Segment([[130.0, 16.0], [138.0, 16.0]], line),
        "16.25 rounds down"
    );
    assert_eq!(
        link([130.0, 3.0, 138.0, 30.0], ink),
        ScenePrim::Segment([[130.0, 17.0], [138.0, 17.0]], line),
        "16.5 rounds up"
    );
}

#[test]
fn the_workspace_bar_is_the_button_shape_clipped_to_its_left_edge() {
    let ink = rgba([200, 0, 0, 255]);
    assert_eq!(
        workspace_bar(NAME, ink),
        ([10.0, 2.0, 14.0, 30.0], ScenePrim::Rect(NAME, 4.0, ink))
    );
}

/// The name stands clear of the bar, the caret at the right edge, both on
/// the button's middle in the widget style's button text.
#[test]
fn the_name_and_caret_stand_on_the_button_middle() {
    let text = |text: &str, at, align, ink: Token| {
        ScenePrim::Text(TextRun {
            at,
            text: text.into(),
            ink: ink.into(),
            align,
            font: FontRole::Button,
            size: 12.5,
        })
    };
    assert_eq!(
        name(NAME, "Default"),
        text("Default", [21.0, 16.0], Align::Left, Token::TextPrimary)
    );
    assert_eq!(
        caret(NAME, "v"),
        text("v", [123.0, 16.0], Align::Right, Token::TextMuted)
    );
}

/// A glyph's fixed size is divided by the font scale, so it paints the same.
#[test]
fn a_square_glyph_is_centred_at_its_fixed_size() {
    let ink = Ink::from(Token::Accent);
    let square = [140.0, 2.0, 168.0, 30.0];
    assert_eq!(
        glyph(square, ("U", 15.5, ink), 1.25),
        ScenePrim::Text(TextRun {
            at: [154.0, 16.0],
            text: "U".into(),
            ink,
            align: Align::Centre,
            font: FontRole::Body,
            size: 12.4,
        })
    );
    assert_eq!(
        unsaved_dot([165.0, 5.0]),
        ScenePrim::Circle([165.0, 5.0], 2.5, Token::Accent.into())
    );
}

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, font: FontRole, size: f32) -> [f32; 2] {
        assert_eq!(font, FontRole::Button);
        assert_eq!(size, FontRole::Button.reference_size());
        [text.chars().count() as f32 * 8.0, 14.0]
    }
}

/// Compact mode drops the workspace name and its colour-bar lead from the
/// measured width while keeping the layout miniature and carets intact.
#[test]
fn widths_and_width_shrink_when_compact_and_grow_with_square_buttons() {
    assert_eq!(shown_name("Default", false), "Default");
    assert_eq!(shown_name("Default", true), "");

    // layout: 7 + 40 + 7 + 8 + 7 = 69
    // full workspace: 4 (bar) + 7 + 56 ("Default") + 7 + 8 + 7 = 89
    assert_eq!(widths(("Default", false), "v", &FixedMeasure), (69.0, 89.0));
    // compact workspace: 0 (no bar) + 7 + 0 + 7 + 8 + 7 = 29
    assert_eq!(widths(("Default", true), "v", &FixedMeasure), (69.0, 29.0));

    // chain: 8 + 69 + 8 + 30 (+) = 115; each square adds 8 + 28 = 36
    assert_eq!(
        width(("Default", false), "v", (false, false), 30.0, &FixedMeasure),
        204.0
    );
    assert_eq!(
        width(("Default", false), "v", (true, false), 30.0, &FixedMeasure),
        240.0
    );
    assert_eq!(
        width(("Default", false), "v", (true, true), 30.0, &FixedMeasure),
        276.0
    );
    assert_eq!(
        width(("Default", true), "v", (false, false), 30.0, &FixedMeasure),
        144.0
    );
    assert_eq!(
        width(("Default", true), "v", (true, true), 30.0, &FixedMeasure),
        216.0
    );
}
