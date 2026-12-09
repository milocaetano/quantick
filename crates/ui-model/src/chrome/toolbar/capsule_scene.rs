//! The capsule chain's faces as scene prims, in window points: each button's
//! face and edge, the links between them, the workspace's colour bar, the
//! name and carets, the square buttons' glyphs and the unsaved dots. The
//! toolbar's widgets allocate the boxes and pick the fills (the widget style's
//! and the workspace's); this places every mark in them. Glyph strings come
//! from the caller's icon font.
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::tab_strip::WORKSPACE_CAPSULE_BAR_PT as BAR;
use quantick_appearance::{FontRole, Token};

/// Rounding of the chain's buttons.
const ROUNDING_PT: f32 = 4.0;
/// The chain's buttons' height: just under the +'s (the trader's ask of
/// 2026-11-24).
pub const HEIGHT_PT: f32 = 28.0;
/// The live layout miniature inside the layout button.
pub const MINIATURE_PT: [f32; 2] = [40.0, 14.0];
/// Air around the miniature, the name and the carets.
pub const PAD_PT: f32 = 7.0;
/// The link between two buttons of the chain: its length.
pub const LINK_PT: f32 = 8.0;
/// The link between two buttons of the chain: its thickness.
const LINK_WIDTH_PT: f32 = 2.0;
/// The unsaved dot's radius.
const DOT_RADIUS_PT: f32 = 2.5;
/// The name and carets: the widget style's button text.
pub const LABEL_FONT: FontRole = FontRole::Button;
/// The square buttons' glyphs: fixed sizes in the body face.
pub const GLYPH_FONT: FontRole = FontRole::Body;

/// The name the capsule paints: none while compact.
#[must_use]
pub fn shown_name(workspace: &str, compact: bool) -> &str {
    if compact { "" } else { workspace }
}

/// The layout and workspace buttons' widths: air, face and caret.
#[must_use]
pub fn widths(
    (workspace, compact): (&str, bool),
    caret_glyph: &str,
    measure: &dyn TextMeasure,
) -> (f32, f32) {
    // Measured in the font the scene paints the label in.
    let text = |text: &str| measure.measure(text, LABEL_FONT, LABEL_FONT.reference_size())[0];
    let caret = text(caret_glyph);
    let name = text(shown_name(workspace, compact));
    let layout = PAD_PT + MINIATURE_PT[0] + PAD_PT + caret + PAD_PT;
    // The name stands clear of the colour bar; compact shows no name.
    let lead = if name > 0.0 { BAR } else { 0.0 };
    (layout, lead + PAD_PT + name + PAD_PT + caret + PAD_PT)
}

/// The width the capsule chain takes, + and square buttons included, for the
/// collapse plan.
#[must_use]
pub fn width(
    (workspace, compact): (&str, bool),
    caret_glyph: &str,
    (unsaved, has_revert): (bool, bool),
    add_button_pt: f32,
    measure: &dyn TextMeasure,
) -> f32 {
    let (layout, workspace) = widths((workspace, compact), caret_glyph, measure);
    let squares = u8::from(unsaved) + u8::from(has_revert);
    let chain = LINK_PT + layout + LINK_PT + add_button_pt;
    workspace + chain + f32::from(squares) * (LINK_PT + HEIGHT_PT)
}

/// A button of the chain: its face and edge, as one shape.
#[must_use]
pub fn button(rect: [f32; 4], fill: Ink, edge: Stroke) -> ScenePrim {
    ScenePrim::Plate(rect, [ROUNDING_PT; 4], fill, Some(edge))
}

/// A short line in `ink` across `rect`'s middle, on a whole point: the link
/// joining two buttons.
#[must_use]
pub fn link([left, top, right, bottom]: [f32; 4], ink: Ink) -> ScenePrim {
    let y = ((top + bottom) / 2.0).round();
    let line = Stroke {
        width: LINK_WIDTH_PT,
        ink,
    };
    ScenePrim::Segment([[left, y], [right, y]], line)
}

/// The workspace's colour as a bar at the name button's left edge, cut by its
/// corner: the button's shape in `ink`, to be clipped to the returned box.
#[must_use]
pub fn workspace_bar(rect: [f32; 4], ink: Ink) -> ([f32; 4], ScenePrim) {
    let [left, top, _, bottom] = rect;
    let clip = [left, top, left + BAR, bottom];
    (clip, ScenePrim::Rect(rect, ROUNDING_PT, ink))
}

/// The workspace's name in the name button, clear of the colour bar.
#[must_use]
pub fn name(rect: [f32; 4], text: &str) -> ScenePrim {
    let at = [rect[0] + BAR + PAD_PT, middle(rect)];
    label(at, text, Align::Left, Token::TextPrimary)
}

/// A button's caret, `glyph`, at its right edge.
#[must_use]
pub fn caret(rect: [f32; 4], glyph: &str) -> ScenePrim {
    let at = [rect[2] - PAD_PT, middle(rect)];
    label(at, glyph, Align::Right, Token::TextMuted)
}

/// A square button's `glyph`, `size` points, centred; `font_scale` is the
/// theme's scale of [`GLYPH_FONT`].
#[must_use]
pub fn glyph(rect: [f32; 4], (glyph, size, ink): (&str, f32, Ink), font_scale: f32) -> ScenePrim {
    let centre = [(rect[0] + rect[2]) / 2.0, middle(rect)];
    ScenePrim::Text(TextRun {
        at: centre,
        text: glyph.to_owned(),
        ink,
        align: Align::Centre,
        font: GLYPH_FONT,
        size: size / font_scale,
    })
}

/// The dot that says the workspace (or its layout) has unsaved edits.
#[must_use]
pub fn unsaved_dot(centre: [f32; 2]) -> ScenePrim {
    ScenePrim::Circle(centre, DOT_RADIUS_PT, Token::Accent.into())
}

fn middle([_, top, _, bottom]: [f32; 4]) -> f32 {
    (top + bottom) / 2.0
}

fn label(at: [f32; 2], text: &str, align: Align, ink: Token) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text: text.to_owned(),
        ink: ink.into(),
        align,
        font: LABEL_FONT,
        size: LABEL_FONT.reference_size(),
    })
}

#[cfg(test)]
#[path = "capsule_scene_tests.rs"]
mod tests;
