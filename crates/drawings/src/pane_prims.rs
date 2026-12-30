//! What a chart band paints around its drawings, as the window's scene painter
//! takes it: the caret that points at an object off the band, and the chip
//! that says what the next click of a placement does. Every colour is fixed
//! bytes from the band's own surface theme.

use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};

use crate::{Drawing, DrawingBand, DrawingTool, Px, PxRect};

/// Half the width of the off-band caret, and how far it stays inside the
/// band's sides.
const OFF_BAND_CARET_HALF_PX: f32 = 3.0;

/// How far the placement hint rides from the cursor, on each axis, so it
/// sits beside it and never under it.
const HINT_CURSOR_OFFSET_PX: f32 = 14.0;

/// The hint's text size, in reference points: the same 10 px plate the ruler
/// readout uses.
const HINT_TEXT_PX: f32 = 10.0;

const HINT_PAD_X_PX: f32 = 5.0;

const HINT_PAD_Y_PX: f32 = 3.0;

const HINT_RADIUS_PX: f32 = 3.0;

/// Mark an object whose every anchor sits outside the band's current range.
///
/// Without it, "the drawing keeps its value and the band re-fits around it"
/// is indistinguishable from "my line vanished". The caret is the paper HUD's
/// own directional language, in the object's own colour, at the object's own
/// x — so the trader reads *where* it went, not merely that something did.
/// `points` are the object's anchors on screen; nothing when one is inside
/// the band, the object has no value to be off it by, or the band is too
/// narrow to hold the caret.
#[must_use]
pub fn off_band_caret<T>(band: PxRect, points: &[Px], drawing: &Drawing<T>) -> Option<ScenePrim> {
    // A time-only object has no value to be off the band by.
    if points.is_empty() || drawing.band == DrawingBand::AllBands {
        return None;
    }
    let above = points.iter().all(|point| point.y < band.top());
    let below = points.iter().all(|point| point.y > band.bottom());
    if !above && !below {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let x = points.iter().map(|point| point.x).sum::<f32>() / points.len() as f32;
    // Inset by the caret's own half-width, not to the raw edge: an object
    // whose anchor is off the left of the window clamps here, and clamping to
    // the edge itself put half the triangle outside the band's clip — the
    // mark then read as a smudge instead of a direction (seen in the visual
    // QA pass of 2026-08-07).
    let (low, high) = (
        band.left() + OFF_BAND_CARET_HALF_PX,
        band.right() - OFF_BAND_CARET_HALF_PX,
    );
    // Also false for a NaN edge, on which `clamp` panics too.
    let x = (low <= high).then(|| x.clamp(low, high))?;
    let (tip, base) = if above {
        (
            band.top() + 1.0,
            band.top() + 1.0 + OFF_BAND_CARET_HALF_PX * 2.0,
        )
    } else {
        (
            band.bottom() - 1.0,
            band.bottom() - 1.0 - OFF_BAND_CARET_HALF_PX * 2.0,
        )
    };
    Some(ScenePrim::Polygon(
        vec![
            [x, tip],
            [x - OFF_BAND_CARET_HALF_PX, base],
            [x + OFF_BAND_CARET_HALF_PX, base],
        ],
        Ink::Rgba(drawing.style.color),
    ))
}

/// Tell the trader what the next click does, beside the cursor.
///
/// A tool that knows says so in words (`placement_hint`); one that does not
/// still reports its progress, because "2/3" beats an object that appears to
/// have stopped responding. Nothing is drawn once the last anchor is placed —
/// there is no next click to describe. The chip flips to the other side of
/// the cursor rather than leave `chart`.
#[must_use]
pub fn placement_hint(
    chart: PxRect,
    cursor: Px,
    tool: DrawingTool,
    placed: usize,
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let required = tool.required_points();
    if required < 2 || placed == 0 || placed >= required {
        return Vec::new();
    }
    let text = tool
        .placement_hint(placed)
        .map_or_else(|| format!("{placed}/{required}"), str::to_owned);
    let [width, height] = measure.measure(&text, FontRole::ChartLabel, HINT_TEXT_PX);
    let size = Px::new(width + 2.0 * HINT_PAD_X_PX, height + 2.0 * HINT_PAD_Y_PX);
    // A hint half off-screen is worse than no hint.
    let mut min = Px::new(
        cursor.x + HINT_CURSOR_OFFSET_PX,
        cursor.y + HINT_CURSOR_OFFSET_PX,
    );
    if min.x + size.x > chart.right() {
        min.x = cursor.x - HINT_CURSOR_OFFSET_PX - size.x;
    }
    if min.y + size.y > chart.bottom() {
        min.y = cursor.y - HINT_CURSOR_OFFSET_PX - size.y;
    }
    let plate = PxRect::from_min_size(min, size);
    vec![
        ScenePrim::Rect(
            [plate.left(), plate.top(), plate.right(), plate.bottom()],
            HINT_RADIUS_PX,
            Ink::Rgba(theme.color(Token::DrawingReadoutPlate)),
        ),
        ScenePrim::Text(TextRun {
            at: [plate.left() + HINT_PAD_X_PX, plate.top() + HINT_PAD_Y_PX],
            text,
            ink: Ink::Rgba(theme.color(Token::TextPrimary)),
            align: Align::TopLeft,
            font: FontRole::ChartLabel,
            size: HINT_TEXT_PX,
        }),
    ]
}

#[cfg(test)]
#[path = "pane_prims_tests.rs"]
mod pane_prims_tests;
