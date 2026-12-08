//! The pointer's vertical guide down one indicator pane, a pane's opt-in
//! "mouse vertical line": a dashed hairline at the pointer's x, cut where the
//! pane ends.
//!
//! The colour is resolved from the theme the caller hands in, the pane's own
//! surface palette, so it travels as bytes.

use quantick_appearance::color::RgbaExt;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_appearance::{ResolvedTheme, Token};

use crate::flow_geometry::FlowRect;

/// Dash length of the guide, in pixels.
pub const GUIDE_DASH_PX: f32 = 4.0;
/// Space between two dashes of the guide, in pixels.
pub const GUIDE_GAP_PX: f32 = 4.0;
/// Stroke width of the guide, in pixels.
const GUIDE_WIDTH_PX: f32 = 1.0;
/// How much of the muted text colour the guide keeps: present enough to line
/// a value up against, faint enough not to read as a plot.
const GUIDE_OPACITY: f32 = 0.42;

/// The dashes of the guide at `x` down `pane`; nothing when `x` is outside
/// the pane. Bounded by the pane's height: one segment per dash.
#[must_use]
pub fn guide_scene(pane: FlowRect, x: f32, theme: &ResolvedTheme) -> Vec<ScenePrim> {
    let middle = (pane.top + pane.bottom) / 2.0;
    let inside = pane.left <= x && x <= pane.right && pane.top <= middle && middle <= pane.bottom;
    if !inside {
        return Vec::new();
    }
    let ink = Ink::Rgba(theme.color(Token::TextMuted).gamma_multiply(GUIDE_OPACITY));
    let line = Stroke {
        width: GUIDE_WIDTH_PX,
        ink,
    };
    let mut prims = Vec::new();
    let mut y = pane.top;
    while y < pane.bottom {
        let end = (y + GUIDE_DASH_PX).min(pane.bottom);
        prims.push(ScenePrim::Segment([[x, y], [x, end]], line));
        // Two additions, not one of the sum: the steps land on the same
        // floats the window painted before this moved here.
        y = y + GUIDE_DASH_PX + GUIDE_GAP_PX;
    }
    prims
}

#[cfg(test)]
#[path = "guide/golden_tests.rs"]
mod golden_tests;
