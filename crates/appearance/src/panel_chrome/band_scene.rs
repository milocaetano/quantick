//! A section band's paint list: the band's fill, the fold triangle and the
//! title in the band's ink, the state words cut to the room left on its
//! right; and the rules under captions and filter bars. The settings panels
//! blit it in the window's palette, so every colour stays a token.

use super::{
    BAND, BAND_PAD_X_PX, BAND_PAD_Y_PX, BAND_STATE_SIZE, BLOCK_EDGE_PX, BLOCK_RADIUS_PX,
    CAPTION_RULE_PX, FOLD_ICON_PX, band_look,
};
use crate::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use crate::{FontRole, Token};

/// What a band leaves between its title and its state words.
const STATE_GAP_PX: f32 = 8.0;

/// A band's height: its title's line and the padding over and under it.
#[must_use]
pub fn band_height(title: &str, measure: &dyn TextMeasure) -> f32 {
    let line = measure.measure(title, FontRole::Body, FontRole::Body.reference_size());
    line[1] + 2.0 * BAND_PAD_Y_PX
}

/// How a band is shown this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandState {
    /// How far open the fold is, `0` shut to `1` open, as it animates.
    pub openness: f32,
    pub hovered: bool,
    pub dark: bool,
    /// The window's gap between an icon and its words.
    pub icon_gap: f32,
}

/// A section's band laid out in `rect`, which [`band_height`] sized: rounded
/// on top, and at its foot too while the fold is shut.
#[must_use]
pub fn band(
    rect: [f32; 4],
    (title, state): (&str, &str),
    shown: BandState,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let radius = BLOCK_RADIUS_PX - BLOCK_EDGE_PX;
    let foot = if shown.openness > 0.0 { 0.0 } else { radius };
    let look = band_look(shown.dark, shown.hovered);
    let ink: Ink = BAND.ink.into();
    let (inside, y) = (left + BAND_PAD_X_PX, (top + bottom) / 2.0);
    let mut prims = vec![
        ScenePrim::Plate(rect, [radius, radius, foot, foot], look.fill.into(), None),
        fold_triangle([inside + FOLD_ICON_PX / 2.0, y], shown.openness, ink),
    ];
    let at = [inside + FOLD_ICON_PX + shown.icon_gap, y];
    let (font, size) = (FontRole::Body, FontRole::Body.reference_size());
    let title_right = at[0] + measure.measure(title, font, size)[0];
    prims.push(ScenePrim::Text(TextRun {
        at,
        text: title.to_owned(),
        ink,
        align: Align::Left,
        font,
        size,
    }));
    let room = right - BAND_PAD_X_PX - title_right - STATE_GAP_PX;
    if room > 0.0 {
        let words = TextRun {
            at: [right - BAND_PAD_X_PX, y],
            text: state.to_owned(),
            ink: look.ink.into(),
            align: Align::Right,
            font: FontRole::Monospace,
            size: BAND_STATE_SIZE,
        };
        prims.push(ScenePrim::FittedText(words, room));
    }
    prims
}

/// A fold triangle in `ink`, [`FOLD_ICON_PX`] across at `centre` whatever
/// the pointer does, turned by `openness` as egui's own: right shut, down
/// open.
#[must_use]
pub fn fold_triangle([x, y]: [f32; 2], openness: f32, ink: Ink) -> ScenePrim {
    let quarter = std::f32::consts::FRAC_PI_2;
    // The renderer's `remap` onto `-quarter..=0`, then its rotor.
    let angle = (1.0 - openness) * -quarter + openness * 0.0;
    let (sin, cos) = angle.sin_cos();
    let half = FOLD_ICON_PX / 2.0;
    let corners = [(-half, -half), (half, -half), (0.0, half)];
    let points = corners.map(|(dx, dy)| [x + (cos * dx - sin * dy), y + (sin * dx + cos * dy)]);
    ScenePrim::Polygon(points.to_vec(), ink)
}

/// A rule in `token` across `x` (left, right), just under `y`.
#[must_use]
pub fn rule([from, to]: [f32; 2], y: f32, token: Token) -> ScenePrim {
    let y = y + CAPTION_RULE_PX;
    let line = Stroke {
        width: CAPTION_RULE_PX,
        ink: token.into(),
    };
    ScenePrim::Segment([[from, y], [to, y]], line)
}

#[cfg(test)]
#[path = "band_scene_tests.rs"]
mod tests;
