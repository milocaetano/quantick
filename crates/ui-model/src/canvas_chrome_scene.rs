//! The canvas's own chrome as scene prims, in window points: folded-pane
//! rails, column and tree dividers, the focus frame, and bare surface fills
//! (overlay takeovers, placeholders, and the flow pane's backdrop).
use quantick_appearance::Token;
use quantick_appearance::rail::rail_inks;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_workspace::canvas::{CanvasRect, RailLook, rail_marks};

/// A solid rectangular backdrop with sharp corners.
#[must_use]
pub fn surface_fill(rect: [f32; 4], ink: Ink) -> ScenePrim {
    ScenePrim::Rect(rect, 0.0, ink)
}

/// A column, context or tree divider line, present only while visible.
#[must_use]
pub fn divider(rect: [f32; 4], visible: bool) -> Option<ScenePrim> {
    visible.then(|| ScenePrim::Rect(rect, 0.0, Token::Border.into()))
}

/// The focus outline inset by half its stroke width inside `band`.
#[must_use]
pub fn focus_frame([left, top, right, bottom]: [f32; 4], width_px: f32) -> ScenePrim {
    let half = width_px / 2.0;
    ScenePrim::RectStroke(
        [left + half, top + half, right - half, bottom - half],
        0.0,
        Stroke {
            width: width_px,
            ink: Token::WidgetActiveBorder.into(),
        },
    )
}

/// A folded side's rail: the workspace's marks for `look`, lit while `hot`.
#[must_use]
pub fn rail(rect: CanvasRect, look: RailLook, hot: bool) -> Vec<ScenePrim> {
    let inks = rail_inks(hot);
    rail_marks(rect, look)
        .into_iter()
        .map(|(mark, ink)| {
            ScenePrim::Rect(
                [mark.x, mark.y, mark.right(), mark.bottom()],
                0.0,
                inks[ink.index()].into(),
            )
        })
        .collect()
}

#[cfg(test)]
#[path = "canvas_chrome_scene_tests.rs"]
mod tests;
