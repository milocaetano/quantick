//! The values the headless drawings carry as copies of the window's own:
//! the theme tokens a mark paints with, the icon font's codepoints and the
//! letters a tool's shortcut names. Each is pinned here to its owner, so a
//! theme or font change that forgets `quantick_drawings` fails rather than
//! leaving a mark in last season's colour.

use eframe::egui;
use egui_phosphor::regular as phosphor;
use quantick_drawings::{icons, palette};

use super::{shortcut_key, to_color32};
use crate::theme;
use quantick_drawings::DRAWING_TOOLS;

#[test]
fn the_mark_palette_is_the_theme() {
    for (name, mark, token) in [
        ("canvas", palette::CANVAS, theme::CANVAS),
        ("text muted", palette::TEXT_MUTED, theme::TEXT_MUTED),
        ("buy", palette::BUY, theme::BUY),
        ("sell", palette::SELL, theme::SELL),
        ("poc", palette::POC, theme::POC),
        ("accent", palette::ACCENT, theme::ACCENT),
        ("casing", palette::CASING, theme::CASING),
        ("draw cyan", palette::DRAW_CYAN, theme::DRAW_CYAN),
    ] {
        assert_eq!(to_color32(mark), token, "{name}");
    }
    assert_eq!(palette::CASING_EXTRA_PX, theme::CASING_EXTRA_PX);
}

#[test]
fn the_tool_glyphs_are_the_icon_font_s() {
    for (mark, font) in [
        (icons::ANCHOR_SIMPLE, phosphor::ANCHOR_SIMPLE),
        (icons::ARROWS_HORIZONTAL, phosphor::ARROWS_HORIZONTAL),
        (
            icons::ARROWS_OUT_LINE_HORIZONTAL,
            phosphor::ARROWS_OUT_LINE_HORIZONTAL,
        ),
        (icons::ARROWS_VERTICAL, phosphor::ARROWS_VERTICAL),
        (icons::ARROW_FAT_DOWN, phosphor::ARROW_FAT_DOWN),
        (icons::ARROW_FAT_UP, phosphor::ARROW_FAT_UP),
        (icons::ARROW_LINE_RIGHT, phosphor::ARROW_LINE_RIGHT),
        (icons::ARROW_UP_RIGHT, phosphor::ARROW_UP_RIGHT),
        (icons::CHART_BAR_HORIZONTAL, phosphor::CHART_BAR_HORIZONTAL),
        (icons::CIRCLE, phosphor::CIRCLE),
        (icons::CROSSHAIR, phosphor::CROSSHAIR),
        (icons::CURSOR, phosphor::CURSOR),
        (icons::FLOW_ARROW, phosphor::FLOW_ARROW),
        (icons::LINE_SEGMENT, phosphor::LINE_SEGMENT),
        (icons::LINE_VERTICAL, phosphor::LINE_VERTICAL),
        (icons::MINUS, phosphor::MINUS),
        (icons::PARALLELOGRAM, phosphor::PARALLELOGRAM),
        (icons::RECTANGLE, phosphor::RECTANGLE),
        (icons::ROWS, phosphor::ROWS),
        (icons::ROWS_PLUS_TOP, phosphor::ROWS_PLUS_TOP),
        (icons::PENCIL_SIMPLE, phosphor::PENCIL_SIMPLE),
        (icons::RULER, phosphor::RULER),
        (icons::SHAPES, phosphor::SHAPES),
        (icons::TEXT_T, phosphor::TEXT_T),
        (icons::TREND_UP, phosphor::TREND_UP),
        (icons::TRIANGLE, phosphor::TRIANGLE),
        (icons::COPY_SIMPLE, phosphor::COPY_SIMPLE),
        (icons::EYE, phosphor::EYE),
        (icons::EYE_SLASH, phosphor::EYE_SLASH),
        (icons::GEAR, phosphor::GEAR),
        (icons::GRID_FOUR, phosphor::GRID_FOUR),
        (icons::LOCK_SIMPLE, phosphor::LOCK_SIMPLE),
        (icons::LOCK_SIMPLE_OPEN, phosphor::LOCK_SIMPLE_OPEN),
        (icons::MAGNET, phosphor::MAGNET),
        (icons::ROBOT, phosphor::ROBOT),
        (
            quantick_ui_model::tool_rail::scene::DOTS_SIX,
            phosphor::DOTS_SIX,
        ),
        (
            quantick_ui_model::tool_rail::scene::DOTS_SIX_VERTICAL,
            phosphor::DOTS_SIX_VERTICAL,
        ),
        (quantick_ui_model::tool_rail::scene::STAR, phosphor::STAR),
        (
            quantick_ui_model::tool_rail::scene::CARET_UP,
            phosphor::CARET_UP,
        ),
        (
            quantick_ui_model::tool_rail::scene::CARET_DOWN,
            phosphor::CARET_DOWN,
        ),
        (
            quantick_ui_model::tool_rail::scene::CARET_LEFT,
            phosphor::CARET_LEFT,
        ),
        (
            quantick_ui_model::tool_rail::scene::CARET_RIGHT,
            phosphor::CARET_RIGHT,
        ),
        (
            quantick_ui_model::drawing_chrome::scene::DOTS_SIX_VERTICAL,
            phosphor::DOTS_SIX_VERTICAL,
        ),
        (
            quantick_ui_model::drawing_chrome::scene::BELL,
            phosphor::BELL,
        ),
    ] {
        assert_eq!(mark, font);
    }
}

#[test]
fn every_tool_shortcut_names_a_key_the_window_has() {
    for tool in DRAWING_TOOLS {
        if let Some(shortcut) = tool.shortcut() {
            let key = shortcut_key(shortcut);
            assert!(
                key.is_some(),
                "{}: no key for {:?}",
                tool.id(),
                shortcut.key
            );
            assert_eq!(
                key.map(egui::Key::name),
                Some(shortcut.key.to_string().as_str()),
                "{}: the rail labels the key it arms",
                tool.id()
            );
        }
    }
}

/// `quantick_drawings`' `legacy_drawings_keep_their_loaded_colour_across_further_saves`
/// premultiplies the layouts fixtures' straight-alpha colours with
/// `quantick_appearance::color::rgba_unmultiplied`; the historical files
/// were written by egui 0.29's own conversion, so the two must agree on every
/// colour those fixtures hold. egui 0.32 premultiplies in gamma space (#5824),
/// so 0.29's answers are written out.
#[test]
fn the_legacy_fixture_colours_premultiply_as_egui_did() {
    for ([r, g, b, a], premultiplied) in [
        ([255, 200, 0, 255], [255, 200, 0, 255]),
        ([40, 160, 220, 128], [27, 117, 162, 128]),
        ([200, 40, 90, 51], [95, 14, 39, 51]),
        ([27, 117, 162, 128], [17, 84, 118, 128]),
        ([95, 14, 39, 51], [42, 3, 13, 51]),
    ] {
        assert_eq!(
            quantick_appearance::color::rgba_unmultiplied(r, g, b, a).to_array(),
            premultiplied,
            "[{r}, {g}, {b}, {a}]"
        );
    }
}
