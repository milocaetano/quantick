//! An indicator's draw objects: its boxes, lines and labels, in bar-index
//! coordinates on the candles' own x-mapping, so they pan and zoom with the
//! bars.

use quantick_appearance::FontRole;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_indicators::{LabelStyle, ObjectSnapshot};

use super::{PlotX, rgba};

/// Label text size for draw objects, in points.
const OBJECT_LABEL_FONT: f32 = 11.0;
/// Padding around a label's text inside its background pill.
const OBJECT_LABEL_PAD: f32 = 3.0;
/// Gap between a label's anchor point and its pill, in pixels.
const OBJECT_LABEL_GAP_PX: f32 = 2.0;
/// Corner radius of a label's pill, in pixels.
const OBJECT_LABEL_ROUNDING_PX: f32 = 3.0;
/// Thinnest stroke a draw object may ask for, in pixels: below this a border
/// disappears entirely on some scale factors.
const MIN_OBJECT_STROKE_PX: f32 = 0.5;

/// One indicator's line/box/label objects over the visible `start..end`
/// rows. The caller picks the y mapping (price scale on the chart, value scale
/// in a pane) and the clip.
#[must_use]
pub fn objects_scene(
    objects: &ObjectSnapshot,
    x: &PlotX<'_>,
    y_of: impl Fn(f64) -> f32,
    (start, end): (usize, usize),
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    // Every sibling plot slices to the visible range, and a label's text is
    // measured only after it passes: 500 labels off-screen cost 500 layouts a
    // frame otherwise. The test is overlap, not containment: a line that
    // starts left of the window and ends right of it crosses the whole screen.
    let visible_span = |lo: i64, hi: i64| {
        let (lo, hi) = (lo.min(hi), lo.max(hi));
        hi >= 0 && (lo as usize) < end && (hi as usize) >= start
    };
    let mut prims = Vec::new();
    for object in &objects.boxes {
        let valid = object.left >= 0
            && object.right >= 0
            && visible_span(object.left, object.right)
            && object.top.is_finite()
            && object.bottom.is_finite();
        if !valid {
            continue;
        }
        let (xa, xb) = (x.x(object.left as usize), x.x(object.right as usize));
        let (ya, yb) = (y_of(object.top), y_of(object.bottom));
        let bounds = [xa.min(xb), ya.min(yb), xa.max(xb), ya.max(yb)];
        prims.push(ScenePrim::Rect(
            bounds,
            0.0,
            Ink::Rgba(rgba(object.bg_color)),
        ));
        let border = Stroke {
            width: object.border_width.max(MIN_OBJECT_STROKE_PX),
            ink: Ink::Rgba(rgba(object.border_color)),
        };
        prims.push(ScenePrim::RectStroke(bounds, 0.0, border));
    }
    for line in &objects.lines {
        let valid = line.x1 >= 0
            && line.x2 >= 0
            && line.y1.is_finite()
            && line.y2.is_finite()
            && visible_span(line.x1, line.x2);
        if !valid {
            continue;
        }
        let stroke = Stroke {
            width: line.width.max(0.5),
            ink: Ink::Rgba(rgba(line.color)),
        };
        let from = [x.x(line.x1 as usize), y_of(line.y1)];
        let to = [x.x(line.x2 as usize), y_of(line.y2)];
        prims.push(ScenePrim::Segment([from, to], stroke));
    }
    for label in &objects.labels {
        if label.x < 0 || !label.y.is_finite() || !visible_span(label.x, label.x) {
            continue;
        }
        let [text_w, text_h] = measure.measure(&label.text, FontRole::Body, OBJECT_LABEL_FONT);
        let (w, h) = (
            text_w + OBJECT_LABEL_PAD * 2.0,
            text_h + OBJECT_LABEL_PAD * 2.0,
        );
        let (ax, ay) = (x.x(label.x as usize), y_of(label.y));
        // Up points up FROM below: the pill hangs under the anchor at lows;
        // down hangs above the anchor at highs.
        let top = match label.style {
            LabelStyle::Up => ay + OBJECT_LABEL_GAP_PX,
            LabelStyle::Down => ay - h - OBJECT_LABEL_GAP_PX,
            LabelStyle::None => ay - h / 2.0,
        };
        let left = ax - w / 2.0;
        let bounds = [left, top, left + w, top + h];
        prims.push(ScenePrim::Rect(
            bounds,
            OBJECT_LABEL_ROUNDING_PX,
            Ink::Rgba(rgba(label.color)),
        ));
        prims.push(ScenePrim::Text(TextRun {
            at: [left + OBJECT_LABEL_PAD, top + OBJECT_LABEL_PAD],
            text: label.text.clone(),
            ink: Ink::Rgba(rgba(label.text_color)),
            align: Align::TopLeft,
            font: FontRole::Body,
            size: OBJECT_LABEL_FONT,
        }));
    }
    prims
}
