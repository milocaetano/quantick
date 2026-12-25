//! The composer of script drawings: an indicator's [`ObjectSnapshot`] in, the
//! shapes its pane paints out, and a badge for every script whose calls were
//! refused or whose drawings were replaced to make room.
//!
//! The candle side draws a drawing's points at their bars, on the candles'
//! own x-mapping, so drawings pan and zoom with the bars. Sizes are points.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_indicators::{Anchor, DrawStatus, Shape, TextAnchor, TextSize};

use super::{PlotX, rgba};
use crate::flow_geometry::FlowRect;
use crate::indicator_views::IndicatorView;

/// Gap between a text and the point it sits above or below, in points.
const TEXT_GAP_PT: f32 = 2.0;
/// Dash and gap of a dashed line, in points.
const DASH_PT: [f32; 2] = [4.0, 4.0];
/// Stroke of a box's border and of an outlined circle, in points.
const OUTLINE_PT: f32 = 1.0;
/// The count badge's font, padding, gap between badges and inset from the
/// corner, in points.
const BADGE_FONT_PT: f32 = 11.0;
const BADGE_PAD_PT: f32 = 3.0;
const BADGE_GAP_PT: f32 = 2.0;
const BADGE_INSET_PT: f32 = 6.0;

/// Where a pane's drawings land.
pub struct ObjectFrame<'a> {
    /// The candles' x-mapping.
    pub x: &'a PlotX<'a>,
    /// Price to screen y on this pane's scale.
    pub y_of: &'a dyn Fn(f64) -> f32,
    /// The visible rows, `start..end`.
    pub rows: (usize, usize),
    /// The pane's box: the badges stack up from its lower left corner.
    pub area: FlowRect,
    pub measure: &'a dyn TextMeasure,
}

/// The drawings of `views` on the candle side, then one badge per view whose
/// calls were refused or whose drawings were replaced.
#[must_use]
pub fn objects_scene<'v>(
    views: impl IntoIterator<Item = &'v IndicatorView>,
    frame: &ObjectFrame<'_>,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    let mut badges = Vec::new();
    for view in views {
        let objects = view.render_objects();
        for drawing in objects.drawings() {
            if drawing.area.on_trail() {
                trail_shape(&mut prims, &drawing.shape, frame);
            }
        }
        if let Some(text) = count_badge(view.label(), &objects.status) {
            badges.push(text);
        }
    }
    badge_scene(&mut prims, &badges, frame);
    prims
}

/// The badge's text for the refused and the replaced, each named apart,
/// `None` without either.
fn count_badge(label: &str, status: &DrawStatus) -> Option<String> {
    let drawings = |n: u64| {
        if n == 1 {
            "1 drawing".to_owned()
        } else {
            format!("{n} drawings")
        }
    };
    let counts = match (status.refused, status.replaced) {
        (0, 0) => return None,
        (refused, 0) => format!("{} refused", drawings(refused)),
        (0, replaced) => format!("{} replaced", drawings(replaced)),
        (refused, replaced) => format!("{} refused, {replaced} replaced", drawings(refused)),
    };
    Some(format!("{label}: {counts}"))
}

fn trail_shape(prims: &mut Vec<ScenePrim>, shape: &Shape, frame: &ObjectFrame<'_>) {
    let (start, end) = frame.rows;
    // Overlap, not containment: a line from left of the window to right of
    // it crosses the whole screen. A text is measured only once it passes.
    let visible = |a: &Anchor, b: &Anchor| {
        let (lo, hi) = (a.bar.min(b.bar), a.bar.max(b.bar));
        lo >= 0
            && (lo as usize) < end
            && (hi as usize) >= start
            && a.price.is_finite()
            && b.price.is_finite()
    };
    let at = |anchor: &Anchor| [frame.x.x(anchor.bar as usize), (frame.y_of)(anchor.price)];
    match shape {
        Shape::Line {
            from,
            to,
            color,
            width,
            dashed,
        } if visible(from, to) => {
            let stroke = Stroke {
                width: *width,
                ink: Ink::Rgba(rgba(*color)),
            };
            let points = [at(from), at(to)];
            prims.push(if *dashed {
                ScenePrim::Dashed(points.to_vec(), stroke, DASH_PT[0], DASH_PT[1])
            } else {
                ScenePrim::Segment(points, stroke)
            });
        }
        Shape::Box {
            from,
            to,
            border,
            fill,
        } if visible(from, to) => {
            let ([xa, ya], [xb, yb]) = (at(from), at(to));
            let bounds = [xa.min(xb), ya.min(yb), xa.max(xb), ya.max(yb)];
            prims.push(ScenePrim::Rect(bounds, 0.0, Ink::Rgba(rgba(*fill))));
            let stroke = Stroke {
                width: OUTLINE_PT,
                ink: Ink::Rgba(rgba(*border)),
            };
            prims.push(ScenePrim::RectStroke(bounds, 0.0, stroke));
        }
        Shape::Text {
            at: point,
            text,
            color,
            size,
            anchor,
        } if visible(point, point) => {
            let size = match size {
                TextSize::Small => 10.0,
                TextSize::Normal => 12.0,
                TextSize::Large => 15.0,
            };
            let [w, h] = frame.measure.measure(text, FontRole::Body, size);
            let [x, y] = at(point);
            let top = match anchor {
                TextAnchor::Above => y - h - TEXT_GAP_PT,
                TextAnchor::Below => y + TEXT_GAP_PT,
                TextAnchor::Center => y - h / 2.0,
            };
            prims.push(ScenePrim::Text(TextRun {
                at: [x - w / 2.0, top],
                text: text.clone(),
                ink: Ink::Rgba(rgba(*color)),
                align: Align::TopLeft,
                font: FontRole::Body,
                size,
            }));
        }
        Shape::Circle {
            at: point,
            radius,
            color,
            filled,
        } if visible(point, point) => {
            let ink = Ink::Rgba(rgba(*color));
            prims.push(if *filled {
                ScenePrim::Circle(at(point), *radius, ink)
            } else {
                let stroke = Stroke {
                    width: OUTLINE_PT,
                    ink,
                };
                ScenePrim::Ring(at(point), *radius, stroke)
            });
        }
        _ => {}
    }
}

/// `badges`, oldest script lowest, stacked up from the area's lower left.
fn badge_scene(prims: &mut Vec<ScenePrim>, badges: &[String], frame: &ObjectFrame<'_>) {
    let mut bottom = frame.area.bottom - BADGE_INSET_PT;
    for text in badges {
        let [w, h] = frame.measure.measure(text, FontRole::Body, BADGE_FONT_PT);
        let left = frame.area.left + BADGE_INSET_PT;
        let top = bottom - h - BADGE_PAD_PT * 2.0;
        let plate = [left, top, left + w + BADGE_PAD_PT * 2.0, bottom];
        prims.push(ScenePrim::Rect(
            plate,
            BADGE_PAD_PT,
            Ink::from(Token::TagBg),
        ));
        prims.push(ScenePrim::Text(TextRun {
            at: [left + BADGE_PAD_PT, top + BADGE_PAD_PT],
            text: text.clone(),
            ink: Ink::from(Token::Warn),
            align: Align::TopLeft,
            font: FontRole::Body,
            size: BADGE_FONT_PT,
        }));
        bottom = top - BADGE_GAP_PT;
    }
}

#[cfg(test)]
#[path = "objects/golden_tests.rs"]
mod golden_tests;
