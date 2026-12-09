//! Golden paint lists for the drawing tool rail, its flyout rows, pinned
//! favorites badge, scroll chevrons, and drop-dock preview.

use super::*;
use quantick_appearance::ResolvedTheme;

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size * 0.5, size]
    }
}

fn lines(prims: &[ScenePrim]) -> Vec<String> {
    prims.iter().map(|prim| format!("{prim:?}")).collect()
}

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
fn rail_edge_hugs_chart_facing_side_for_each_dock() {
    let rect = [0.0, 40.0, 44.0, 600.0];
    golden(
        &[
            rail_edge(ToolboxDock::Left, rect),
            rail_edge(ToolboxDock::Top, [0.0, 0.0, 800.0, 44.0]),
            rail_edge(ToolboxDock::Bottom, [0.0, 556.0, 800.0, 600.0]),
        ],
        &[
            "Segment([[44.0, 40.0], [44.0, 600.0]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Segment([[0.0, 44.0], [800.0, 44.0]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Segment([[0.0, 556.0], [800.0, 556.0]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
        ],
    );
}

#[test]
fn grip_and_separator_follow_orientation_and_hover() {
    golden(
        &[
            grip([6.0, 6.0, 38.0, 22.0], true, false),
            grip([6.0, 6.0, 22.0, 38.0], false, true),
            separator([6.0, 100.0, 38.0, 101.0], true),
            separator([100.0, 6.0, 101.0, 38.0], false),
        ],
        &[
            "Text(TextRun { at: [22.0, 14.0], text: \"\\u{e794}\", ink: Token(TextFaint, 1.0), align: Centre, font: Body, size: 14.0 })",
            "Text(TextRun { at: [14.0, 22.0], text: \"\\u{eae2}\", ink: Token(TextMuted, 1.0), align: Centre, font: Body, size: 14.0 })",
            "Segment([[8.0, 100.5], [36.0, 100.5]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
            "Segment([[100.5, 8.0], [100.5, 36.0]], Stroke { width: 1.0, ink: Token(Border, 1.0) })",
        ],
    );
}

#[test]
fn drop_preview_paints_tinted_band_and_accent_edge() {
    let theme = ResolvedTheme::bundled_dark();
    let prims = drop_preview(ToolboxDock::Left, [0.0, 0.0, 1000.0, 600.0], theme);
    assert_eq!(prims.len(), 2);
    assert!(matches!(prims[0], ScenePrim::Rect(_, 0.0, Ink::Rgba(_))));
    assert!(matches!(
        prims[1],
        ScenePrim::Rect(_, 0.0, Ink::Token(Token::Accent, 1.0))
    ));
}

#[test]
fn badge_sizes_from_measured_text_and_anchors_bottom_right() {
    let prims = badge([10.0, 20.0, 42.0, 52.0], "2/3", Token::Accent.into(), &FixedMeasure);
    golden(
        &prims,
        &[
            "Rect([20.5, 38.0, 40.0, 50.0], 3.0, Token(Inset, 1.0))",
            "Text(TextRun { at: [23.5, 44.0], text: \"2/3\", ink: Token(Accent, 1.0), align: Left, font: Monospace, size: 9.0 })",
        ],
    );
}

#[test]
fn family_caret_switches_ink_across_armed_hovered_and_idle() {
    let button = [10.0, 20.0, 42.0, 52.0];
    golden(
        &[
            family_caret(button, true, false),
            family_caret(button, false, true),
            family_caret(button, false, false),
        ],
        &[
            "Polygon([[34.0, 49.0], [39.0, 49.0], [39.0, 44.0]], Token(Accent, 1.0))",
            "Polygon([[34.0, 49.0], [39.0, 49.0], [39.0, 44.0]], Token(TextPrimary, 1.0))",
            "Polygon([[34.0, 49.0], [39.0, 49.0], [39.0, 44.0]], Token(TextFaint, 1.0))",
        ],
    );
}

#[test]
fn flyout_row_paints_glyph_tool_with_hover_star_name_and_shortcut() {
    let theme = ResolvedTheme::bundled_dark();
    let trend_line = DrawingTool::by_id("trend-line").expect("trend-line registered");
    let prims = flyout_row([0.0, 0.0, 200.0, 26.0], trend_line, false, true, false, theme);
    golden(
        &prims,
        &[
            "Rect([0.0, 0.0, 200.0, 26.0], 4.0, Token(HoverFill, 1.0))",
            "Text(TextRun { at: [12.0, 13.0], text: \"\\u{e4ae}\", ink: Token(TextMuted, 1.0), align: Centre, font: Body, size: 18.0 })",
            "Text(TextRun { at: [190.0, 13.0], text: \"\\u{e46a}\", ink: Token(TextFaint, 1.0), align: Centre, font: Body, size: 9.0 })",
            "Text(TextRun { at: [26.0, 13.0], text: \"Trend line\", ink: Token(TextPrimary, 1.0), align: Left, font: Body, size: 12.0 })",
            "Text(TextRun { at: [174.0, 13.0], text: \"T\", ink: Token(TextFaint, 1.0), align: Right, font: Body, size: 11.0 })",
        ],
    );
}

#[test]
fn flyout_row_paints_vector_icon_strokes_dots_and_letter_when_present() {
    let theme = ResolvedTheme::bundled_dark();
    let fib = DrawingTool::by_id("fib-retracement").expect("fib-retracement registered");
    let prims = flyout_row([0.0, 0.0, 200.0, 26.0], fib, true, false, true, theme);
    assert!(matches!(prims[0], ScenePrim::Rect(_, 4.0, Ink::Rgba(_))));
    assert!(prims.iter().any(|p| matches!(p, ScenePrim::Line(_, _))));
    assert!(prims.iter().any(|p| matches!(p, ScenePrim::Circle(_, _, _))));
    assert!(prims.iter().any(|p| matches!(p, ScenePrim::FixedText(_))));
    assert!(prims.iter().any(|p| matches!(
        p,
        ScenePrim::Text(run) if run.text == STAR && run.ink == Ink::from(Token::Accent)
    )));
}

#[test]
fn favorite_star_and_band_chevrons_match_orientation_and_state() {
    golden(
        &[
            favorite_star([10.0, 20.0, 42.0, 52.0]),
            band_chevron([0.0, 0.0, 32.0, 18.0], true, true, true, true),
            band_chevron([0.0, 0.0, 32.0, 18.0], true, false, false, false),
            band_chevron([0.0, 0.0, 18.0, 32.0], false, true, true, false),
            band_chevron([0.0, 0.0, 18.0, 32.0], false, false, true, false),
        ],
        &[
            "Text(TextRun { at: [39.0, 23.0], text: \"\\u{e46a}\", ink: Token(Accent, 1.0), align: TopRight, font: Body, size: 8.0 })",
            "Text(TextRun { at: [16.0, 9.0], text: \"\\u{e13c}\", ink: Token(TextPrimary, 1.0), align: Centre, font: Body, size: 12.0 })",
            "Text(TextRun { at: [16.0, 9.0], text: \"\\u{e136}\", ink: Token(TextFaint, 1.0), align: Centre, font: Body, size: 12.0 })",
            "Text(TextRun { at: [9.0, 16.0], text: \"\\u{e138}\", ink: Token(TextMuted, 1.0), align: Centre, font: Body, size: 12.0 })",
            "Text(TextRun { at: [9.0, 16.0], text: \"\\u{e13a}\", ink: Token(TextMuted, 1.0), align: Centre, font: Body, size: 12.0 })",
        ],
    );
}
