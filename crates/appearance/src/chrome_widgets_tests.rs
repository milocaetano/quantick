//! Headless golden tests for [`crate::chrome_widgets`].

use crate::chrome_widgets::{
    ACTIVE_MARKER_INSET_PX, ACTIVE_MARKER_WIDTH_PX, ADD_ROW_PX, FEED_CORNER_RADIUS_PX, FeedPopup,
    ICON_CORNER_RADIUS, IconGlyph, LAYOUT_LABEL_SIZE_PX, LAYOUT_TAB_PAD_X_PX, MarkerEdge,
    add_button, add_row, feed_popup, icon_button, layout_strip_chrome, layout_strip_tab,
    layout_tab_width, market_chip, toolbar_separator, vector_icon,
};
use crate::color::{RgbaExt, WHITE};
use crate::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, texts};
use crate::{FontRole, PremultipliedRgba, Token, Typography};

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, font: FontRole, size: f32) -> [f32; 2] {
        assert_eq!(font, FontRole::Body);
        assert_eq!(size, LAYOUT_LABEL_SIZE_PX);
        [text.chars().count() as f32 * size * 0.5, size]
    }
}

#[test]
fn toolbar_separator_is_a_border_fill() {
    assert_eq!(
        toolbar_separator([10.0, 0.0, 11.0, 43.0]),
        ScenePrim::Rect([10.0, 0.0, 11.0, 43.0], 0.0, Token::Border.into()),
    );
}

#[test]
fn market_chip_outlines_inset_and_centres_venue_letter() {
    let prims = market_chip([10.0, 14.0, 26.0, 30.0], 'B');
    assert_eq!(prims.len(), 2);
    assert_eq!(
        prims[0],
        ScenePrim::OutlinedRect(
            [10.0, 14.0, 26.0, 30.0],
            4.0,
            Token::Inset.into(),
            Stroke {
                width: 1.0,
                ink: Token::Border.into(),
            },
        ),
    );
    assert_eq!(texts(&prims).collect::<Vec<_>>(), vec!["B"]);
}

#[test]
fn add_button_switches_theme_grammar_and_dims_when_lit() {
    let dark_idle = add_button([0.0, 0.0, 30.0, 30.0], true, false, None, "+");
    assert!(matches!(
        &dark_idle[0],
        ScenePrim::Plate(_, [4.0, 4.0, 4.0, 4.0], Ink::Token(Token::Accent, a), None)
            if (*a - 1.0).abs() < 1e-6
    ));
    let dark_lit = add_button([0.0, 0.0, 30.0, 30.0], true, true, None, "+");
    assert!(matches!(
        &dark_lit[0],
        ScenePrim::Plate(_, _, Ink::Token(Token::Accent, a), None) if (*a - 0.85).abs() < 1e-6
    ));
    let light_lit = add_button([0.0, 0.0, 30.0, 30.0], false, true, None, "+");
    assert!(matches!(
        &light_lit[0],
        ScenePrim::Plate(_, _, Ink::Rgba(c), Some(_)) if *c == WHITE.gamma_multiply(0.85)
    ));
    let tint = Stroke {
        width: 1.0,
        ink: Ink::Rgba(PremultipliedRgba::from_rgb(10, 20, 30)),
    };
    let tinted = add_button([0.0, 0.0, 30.0, 30.0], true, false, Some(tint), "+");
    assert!(matches!(&tinted[0], ScenePrim::Plate(_, _, _, Some(s)) if *s == tint));
}

#[test]
fn add_row_emits_hover_and_dims_when_not_ready() {
    let rect = [0.0, 0.0, 280.0, ADD_ROW_PX];
    let hovered = add_row(rect, "I", "Chart", "Candles", true, true);
    assert_eq!(hovered.len(), 5);
    assert_eq!(
        hovered[0],
        ScenePrim::Rect(rect, 4.0, Token::HoverFill.into())
    );
    assert_eq!(
        texts(&hovered).collect::<Vec<_>>(),
        vec!["I", "Chart", "Candles"]
    );

    let disabled = add_row(rect, "I", "Chart", "Candles", false, true);
    assert_eq!(disabled.len(), 4);
    for prim in &disabled[1..] {
        assert!(matches!(
            prim,
            ScenePrim::FixedText(run) if matches!(run.ink, Ink::Token(_, a) if (a - 0.45).abs() < 1e-6)
        ));
    }
}

#[test]
fn vector_icon_emits_lines_dots_and_letter_in_order() {
    let strokes: &[&[(f32, f32)]] = &[&[(0.0, 1.0), (1.0, 0.0)]];
    let dots = &[(0.5, 0.5)];
    let prims = vector_icon(
        [10.0, 20.0, 28.0, 38.0],
        strokes,
        dots,
        Some(("R", (0.2, 0.3), 0.5)),
        Token::Accent.into(),
    );
    assert_eq!(prims.len(), 3);
    assert!(matches!(&prims[0], ScenePrim::Line(pts, _) if pts == &[[10.0, 38.0], [28.0, 20.0]]));
    assert!(matches!(&prims[1], ScenePrim::Circle([19.0, 29.0], r, _) if (*r - 1.9).abs() < 1e-4));
    assert_eq!(texts(&prims).collect::<Vec<_>>(), vec!["R"]);
}

#[test]
fn icon_button_emits_fill_glyph_marker_and_focus_ring() {
    let rect = [0.0, 0.0, 32.0, 32.0];
    let prims = icon_button(
        rect,
        Some(Token::HoverFill.into()),
        IconGlyph::Glyph {
            text: "X",
            size: 16.0,
        },
        Token::Accent.into(),
        Some((MarkerEdge::Left, Token::Accent.into())),
        Some(Token::Accent.into()),
    );
    assert_eq!(prims.len(), 4);
    assert_eq!(
        prims[0],
        ScenePrim::Rect(rect, ICON_CORNER_RADIUS, Token::HoverFill.into())
    );
    assert_eq!(
        prims[2],
        ScenePrim::Rect([0.0, 6.0, 2.0, 26.0], 1.0, Token::Accent.into())
    );
    assert!(matches!(
        &prims[3],
        ScenePrim::RectStroke([1.0, 1.0, 31.0, 31.0], r, _) if (*r - ICON_CORNER_RADIUS).abs() < 1e-6
    ));
}

#[test]
fn layout_strip_chrome_and_tabs_emit_expected_prims() {
    let chrome = layout_strip_chrome([0.0, 500.0, 800.0, 528.0]);
    assert_eq!(chrome.len(), 2);
    assert_eq!(
        chrome[0],
        ScenePrim::Rect([0.0, 500.0, 800.0, 528.0], 0.0, Token::Chrome.into())
    );
    assert!(matches!(
        &chrome[1],
        ScenePrim::Segment([[0.0, 500.0], [800.0, 500.0]], _)
    ));

    let active = layout_strip_tab([10.0, 500.0, 90.0, 528.0], "Scalp", true, false);
    assert_eq!(active.len(), 3);
    assert_eq!(texts(&active).collect::<Vec<_>>(), vec!["Scalp"]);
    assert!(matches!(&active[2], ScenePrim::Rect(_, r, Ink::Token(Token::Accent, _)) if *r == 0.0));

    let idle = layout_strip_tab([92.0, 500.0, 160.0, 528.0], "Swing", false, false);
    assert_eq!(idle.len(), 1);
    assert_eq!(texts(&idle).collect::<Vec<_>>(), vec!["Swing"]);
}

#[test]
fn layout_tab_width_measures_label_with_horizontal_padding() {
    let width = layout_tab_width("Scalp", &FixedMeasure);
    let expected_label = 5.0 * LAYOUT_LABEL_SIZE_PX * 0.5;
    assert_eq!(width, expected_label + 2.0 * LAYOUT_TAB_PAD_X_PX);
}

#[test]
fn marker_bars_hug_their_edge_inset_from_both_ends() {
    let rect = [100.0, 200.0, 132.0, 232.0];
    assert_eq!(
        MarkerEdge::Left.bar(rect),
        [
            rect[0],
            rect[1] + ACTIVE_MARKER_INSET_PX,
            rect[0] + ACTIVE_MARKER_WIDTH_PX,
            rect[3] - ACTIVE_MARKER_INSET_PX,
        ]
    );
    assert_eq!(
        MarkerEdge::Top.bar(rect),
        [
            rect[0] + ACTIVE_MARKER_INSET_PX,
            rect[1],
            rect[2] - ACTIVE_MARKER_INSET_PX,
            rect[1] + ACTIVE_MARKER_WIDTH_PX,
        ]
    );
    assert_eq!(
        MarkerEdge::Bottom.bar(rect),
        [
            rect[0] + ACTIVE_MARKER_INSET_PX,
            rect[3] - ACTIVE_MARKER_WIDTH_PX,
            rect[2] - ACTIVE_MARKER_INSET_PX,
            rect[3],
        ]
    );
}

#[test]
fn feed_popup_emits_chrome_dot_and_wrapped_copy() {
    let typography = Typography::default();
    let spec = FeedPopup {
        popup: [100.0, 200.0, 440.0, 360.0],
        accent: Token::LoadingTitle.into(),
        text_width: 296.0,
        headline: "MetaTrader 5 disconnected",
        headline_height: 18.0,
        step: Some("Check the terminal."),
        caption: "Reload replaces buffered bars.",
        primary_bottom: 310.0,
    };
    let prims = feed_popup(&spec, &typography);
    assert_eq!(prims.len(), 6);
    assert_eq!(
        prims[0],
        ScenePrim::Rect(spec.popup, FEED_CORNER_RADIUS_PX, Token::Chrome.into())
    );
    assert!(matches!(&prims[1], ScenePrim::RectStroke(r, _, _) if *r == spec.popup));
    assert!(matches!(&prims[2], ScenePrim::Circle(_, r, _) if (*r - 4.0).abs() < 1e-6));
    assert_eq!(
        texts(&prims).collect::<Vec<_>>(),
        vec![
            "MetaTrader 5 disconnected",
            "Check the terminal.",
            "Reload replaces buffered bars."
        ]
    );
    assert!(matches!(
        &prims[3],
        ScenePrim::FixedText(run) if run.align == Align::TopLeft && run.wrap == Some(296.0)
    ));
}
