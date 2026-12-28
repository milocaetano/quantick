//! The canvas's own chrome as scene prims, in window points: folded panes'
//! handles, column and tree dividers, the focus frame, and bare surface fills
//! (overlay takeovers, placeholders, and the flow pane's backdrop).
use quantick_appearance::FontFamily;
use quantick_appearance::Token;
use quantick_appearance::scene::{Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke};
use quantick_workspace::canvas::RailHandle;

/// A solid rectangular backdrop with sharp corners.
#[must_use]
pub fn surface_fill(rect: [f32; 4], ink: Ink) -> ScenePrim {
    ScenePrim::Rect(rect, 0.0, ink)
}

/// A column, context or tree divider, present only while visible: its band in
/// the chrome's colour, and a hairline on its left or top edge.
#[must_use]
pub fn divider(band: [f32; 4], visible: bool) -> Option<[ScenePrim; 2]> {
    let [left, top, right, bottom] = band;
    let line = if right - left < bottom - top {
        [left, top, left + 1.0, bottom]
    } else {
        [left, top, right, top + 1.0]
    };
    let line = surface_fill(line, Token::Border.into());
    visible.then(|| [surface_fill(band, Token::Chrome.into()), line])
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

/// Size of the count on a handle, in fixed points.
const HANDLE_COUNT_FONT_PX: f32 = 11.0;

/// The handle of folded panes: its outline, its fill and the count on it.
/// `on_flow`: it lies on the order flow's header.
#[must_use]
pub fn fold_handle(handle: RailHandle, on_flow: bool) -> Vec<ScenePrim> {
    let (at, [left, top, right, bottom]) = (handle.rect, handle.outline);
    let (fill, ink) = match (handle.lit, handle.count) {
        (true, _) => (Token::FoldHandleHover, Token::FoldHandleEdge),
        (false, Some(_)) => (Token::FoldCount, Token::FoldCountInk),
        // The flow pane's header is dark in Light too.
        (false, None) if on_flow => (Token::FlowKeyUnlitInk, Token::FoldHandleEdge),
        (false, None) => (Token::FoldHandle, Token::FoldHandleEdge),
    };
    let around = [
        at.x - left,
        at.y - top,
        at.right() + right,
        at.bottom() + bottom,
    ];
    let rim = |radius: f32| if radius > 0.0 { radius + 1.0 } else { 0.0 };
    let within = [at.x, at.y, at.right(), at.bottom()];
    let edge = Token::FoldHandleEdge;
    let mut prims = vec![
        ScenePrim::Plate(around, handle.corners.map(rim), edge.into(), None),
        ScenePrim::Plate(within, handle.corners, fill.into(), None),
    ];
    if let Some(count) = handle.count {
        prims.push(ScenePrim::FixedText(FixedRun {
            at: [at.x + at.w / 2.0, at.y + at.h / 2.0],
            text: count.to_string(),
            ink: ink.into(),
            align: Align::InkCentre,
            font: FixedFont {
                family: FontFamily::Proportional,
                size: HANDLE_COUNT_FONT_PX,
                bold: true,
                italic: false,
            },
            wrap: None,
        }));
    }
    prims
}

#[cfg(test)]
#[path = "canvas_chrome_scene_tests.rs"]
mod tests;
