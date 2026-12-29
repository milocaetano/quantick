//! Golden paint lists for the drawing context bar, its swatches and width
//! popover rows, the linked-alert clock marker, and the inspector title bar.

use super::*;
use quantick_appearance::scene::testkit::lines;
use quantick_appearance::{PremultipliedRgba, ResolvedTheme};

#[track_caller]
fn golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual = lines(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

#[test]
fn bar_grip_and_separator_match_geometry_and_hover() {
    golden(
        &[
            bar_grip([0.0, 0.0, 14.0, 32.0], false),
            bar_grip([0.0, 0.0, 14.0, 32.0], true),
            bar_separator([20.0, 0.0, 21.0, 32.0]),
        ],
        &[
            "Text(TextRun { at: [7.0, 16.0], text: \"\\u{eae2}\", ink: Token(TextFaint, 1.0), align: Centre, font: Body, size: 14.0 })",
            "Text(TextRun { at: [7.0, 16.0], text: \"\\u{eae2}\", ink: Token(TextMuted, 1.0), align: Centre, font: Body, size: 14.0 })",
            "Segment([[20.5, 8.0], [20.5, 24.0]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
        ],
    );
}

#[test]
fn swatch_and_width_slots_centre_their_previews() {
    let swatch = PremultipliedRgba::from_rgb(0x40, 0x90, 0xE0);
    let mut prims = swatch_slot([0.0, 0.0, 32.0, 32.0], swatch);
    prims.push(width_slot([32.0, 0.0, 64.0, 32.0], 2.0, false));
    prims.push(width_slot([32.0, 0.0, 64.0, 32.0], 3.0, true));
    golden(
        &prims,
        &[
            "Rect([6.0, 6.0, 26.0, 26.0], 4.0, Rgba(PremultipliedRgba([64, 144, 224, 255])))",
            "RectStroke([6.0, 6.0, 26.0, 26.0], 4.0, Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Segment([[39.0, 16.0], [57.0, 16.0]], Stroke { width: 2.0, ink: Token(TextMuted, 1.0) })",
            "Segment([[39.0, 16.0], [57.0, 16.0]], Stroke { width: 3.0, ink: Token(TextPrimary, 1.0) })",
        ],
    );
}

#[test]
fn palette_swatch_distinguishes_selected_hovered_and_idle() {
    let swatch = PremultipliedRgba::from_rgb(0xE0, 0x50, 0x50);
    let rect = [10.0, 10.0, 32.0, 32.0];
    golden(
        &palette_swatch(rect, swatch, true, false),
        &[
            "Rect([10.0, 10.0, 32.0, 32.0], 4.0, Rgba(PremultipliedRgba([224, 80, 80, 255])))",
            "RectStroke([8.5, 8.5, 33.5, 33.5], 5.0, Stroke { width: 2.0, ink: Token(TextPrimary, 1.0) })",
        ],
    );
    golden(
        &palette_swatch(rect, swatch, false, true),
        &[
            "Rect([10.0, 10.0, 32.0, 32.0], 4.0, Rgba(PremultipliedRgba([224, 80, 80, 255])))",
            "RectStroke([10.0, 10.0, 32.0, 32.0], 4.0, Stroke { width: 1.0, ink: Token(TextMuted, 1.0) })",
        ],
    );
    golden(
        &palette_swatch(rect, swatch, false, false),
        &["Rect([10.0, 10.0, 32.0, 32.0], 4.0, Rgba(PremultipliedRgba([224, 80, 80, 255])))"],
    );
}

#[test]
fn width_popover_row_paints_backdrop_preview_and_label() {
    let theme = ResolvedTheme::bundled_dark();
    let hovered = width_popover_row([0.0, 0.0, 132.0, 26.0], 2.0, "2 px", false, true, theme);
    golden(
        &hovered,
        &[
            "Rect([0.0, 0.0, 132.0, 26.0], 4.0, Token(HoverFill, 1.0))",
            "Segment([[8.0, 13.0], [44.0, 13.0]], Stroke { width: 2.0, ink: Token(TextMuted, 1.0) })",
            "Text(TextRun { at: [124.0, 13.0], text: \"2 px\", ink: Token(TextFaint, 1.0), align: Right, font: Body, size: 11.0 })",
        ],
    );
    let active = width_popover_row([0.0, 0.0, 132.0, 26.0], 3.0, "3 px", true, false, theme);
    assert_eq!(active.len(), 3);
    assert!(matches!(active[0], ScenePrim::Rect(_, 4.0, Ink::Rgba(_))));
    assert!(matches!(
        active[1],
        ScenePrim::Segment(_, Stroke { width, ink: Ink::Token(Token::Accent, 1.0) }) if (width - 3.0).abs() < f32::EPSILON
    ));
}

#[test]
fn alert_marker_and_inspector_title_anchor_cleanly() {
    let ink = Ink::from(Token::Accent);
    golden(
        &alert_marker([220.0, 50.0], ink),
        &[
            "Rect([211.0, 41.0, 229.0, 59.0], 4.0, Token(Chrome, 1.0))",
            "RectStroke([211.0, 41.0, 229.0, 59.0], 4.0, Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Text(TextRun { at: [220.0, 50.0], text: \"\\u{e006}\", ink: Token(Accent, 1.0), align: InkCentre, font: Body, size: 14.0 })",
        ],
    );
    golden(
        &inspector_title([10.0, 20.0, 240.0, 48.0], "Trend line", true),
        &[
            "Text(TextRun { at: [12.0, 34.0], text: \"\\u{eae2}\", ink: Token(TextFaint, 1.0), align: Left, font: Body, size: 14.0 })",
            "Text(TextRun { at: [28.0, 34.0], text: \"Trend line\", ink: Token(TextPrimary, 1.0), align: Left, font: Body, size: 13.0 })",
        ],
    );
    golden(
        &inspector_title([10.0, 20.0, 240.0, 48.0], "Trend line · RSI", false),
        &[
            "Text(TextRun { at: [12.0, 34.0], text: \"Trend line · RSI\", ink: Token(TextPrimary, 1.0), align: Left, font: Body, size: 13.0 })",
        ],
    );
}
