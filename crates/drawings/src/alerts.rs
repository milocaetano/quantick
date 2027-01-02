//! Pure drawing projections for the reusable alert observer.
use quantick_alerts::{Geometry, Line, Point, TargetKind, Unavailable};

use crate::{DrawingTool, Px, PxRect, pos2};

/// Side of the chip the alarm clock sits on, at a drawing.
pub const MARK_CHIP_PX: f32 = 12.0;
/// How far above its line the chip's centre rides, so the line stays clear.
const MARK_LIFT_PX: f32 = MARK_CHIP_PX * 0.5 + 1.0;
/// Room between the chip's centre and a grab point's, on either axis.
const MARK_HANDLE_CLEARANCE_PX: f32 = MARK_CHIP_PX * 0.5 + crate::SELECTED_ANCHOR_RADIUS_PX + 2.0;
/// Room between the chip and the right border of the area it sits in.
const MARK_EDGE_GAP_PX: f32 = 4.0;

/// Every alert fact a pane's drawings supply, in drawing order, borrowed.
/// Named, not `impl Iterator`, so an object-safe observer can take it.
pub struct Facts<'a, T = DrawingTool> {
    drawings: std::slice::Iter<'a, crate::Drawing<T>>,
    key: Option<&'a quantick_workspace::market_settings::DrawingKey>,
}

impl<'a> Iterator for Facts<'a, DrawingTool> {
    type Item = quantick_alerts::observer::Drawing<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let key = self.key;
        self.drawings.find_map(|drawing| fact(drawing, key))
    }
}

impl crate::Drawings<DrawingTool> {
    /// The alert facts of these drawings under the pane's market `key`.
    pub fn alert_facts<'a>(
        &'a self,
        key: Option<&'a quantick_workspace::market_settings::DrawingKey>,
    ) -> Facts<'a, DrawingTool> {
        Facts {
            drawings: self.items().iter(),
            key,
        }
    }
}

/// Supply mirror provenance from the existing durable drawing owner contract.
pub fn fact<'a>(
    drawing: &'a crate::Drawing<DrawingTool>,
    key: Option<&quantick_workspace::market_settings::DrawingKey>,
) -> Option<quantick_alerts::observer::Drawing<'a>> {
    let target = drawing.durable_identity.as_ref()?;
    let known_mirror = key.is_some_and(|key| {
        let key = if drawing.all_timeframes() {
            key.all_timeframes_key()
        } else {
            key.clone()
        };
        quantick_workspace::drawing_identity::belongs_to(target, &key)
    });
    Some(quantick_alerts::observer::Drawing {
        target,
        geometry: project(drawing),
        known_mirror,
    })
}

/// How a tool reaches past the anchors it was drawn through, as it paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// A segment: it stops at its anchors.
    Segment,
    /// A ray: on past the second anchor, whichever way it was drawn.
    PastSecond,
    /// An infinite line: past both anchors.
    Both,
}

/// What an addressable tool projects to. [`shape`] is the single owner of
/// "which drawings take an alert, and as what".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A flat level named by one anchor; `left` when it also runs left of it.
    Level { left: bool },
    /// Geometry through two or more anchors.
    Through(Anchored),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Anchored {
    Line(Reach),
    Channel,
    Rectangle,
}

fn shape(tool: &str) -> Option<Shape> {
    Some(match tool {
        "trend-line" | "arrow" => Shape::Through(Anchored::Line(Reach::Segment)),
        "ray" => Shape::Through(Anchored::Line(Reach::PastSecond)),
        "extended-line" => Shape::Through(Anchored::Line(Reach::Both)),
        "horizontal-line" => Shape::Level { left: true },
        "horizontal-ray" => Shape::Level { left: false },
        "parallel-channel" => Shape::Through(Anchored::Channel),
        "rectangle" => Shape::Through(Anchored::Rectangle),
        _ => return None,
    })
}

/// The alert target family a drawing tool projects to, or `None` when alerts
/// cannot address it.
#[must_use]
pub fn target_kind(tool: &str) -> Option<TargetKind> {
    shape(tool).map(|shape| match shape {
        Shape::Level { .. } | Shape::Through(Anchored::Line(_)) => TargetKind::Line,
        Shape::Through(Anchored::Channel) => TargetKind::Channel,
        Shape::Through(Anchored::Rectangle) => TargetKind::Rectangle,
    })
}

/// Where the alarm clock sits on a drawing of `tool`: just above its painted
/// line, level or top edge, as far right as `area` and the `handles` leave
/// room, or past its right-hand anchor when it is too short for that, on a
/// whole point. `points` are its anchors on screen. `None` when nothing of it
/// in view has that room.
#[must_use]
pub fn mark_point(tool: &str, points: &[Px], handles: &[Px], area: PxRect) -> Option<Px> {
    let mut inner = area.shrink(MARK_CHIP_PX * 0.5);
    inner.max.x -= MARK_EDGE_GAP_PX;
    let first = *points.first()?;
    let second = points.get(1).copied();
    let clear = |at: Px| {
        handles.iter().all(|handle| {
            (handle.x - at.x).abs().max((handle.y - at.y).abs()) >= MARK_HANDLE_CLEARANCE_PX
        })
    };
    let lifted = |x: f32, y: f32| pos2(x, (y.round() - MARK_LIFT_PX).max(inner.top()));
    let beside = || {
        let seen = points.iter().filter(|point| inner.contains(**point));
        let end = seen.max_by(|a, b| a.x.total_cmp(&b.x))?;
        let at = lifted((end.x + MARK_HANDLE_CLEARANCE_PX).ceil(), end.y);
        (inner.contains(at) && clear(at)).then_some(at)
    };
    let on = |from: Px, to: Px, reach: [f32; 2]| -> Option<Px> {
        let [start, end] = visible(from, to, reach, inner)?;
        // Walk in from the right-hand end (the upper one of an upright line).
        let (end, start) = if (end.x, -end.y) >= (start.x, -start.y) {
            (end, start)
        } else {
            (start, end)
        };
        let back = start - end;
        let steps = back.length_sq().sqrt().ceil().max(1.0);
        (0..=steps as u32)
            .map(|step| end + back * (step as f32 / steps))
            .map(|at| lifted(at.x.round(), at.y))
            .find(|at| clear(*at))
    };
    let found = match shape(tool)? {
        Shape::Level { left } => {
            let back = if left { f32::NEG_INFINITY } else { 0.0 };
            let ahead = pos2(first.x + 1.0, first.y);
            on(first, ahead, [back, f32::INFINITY])
        }
        Shape::Through(Anchored::Line(reach)) => {
            let back = if reach == Reach::Both {
                f32::NEG_INFINITY
            } else {
                0.0
            };
            let ahead = if reach == Reach::Segment {
                1.0
            } else {
                f32::INFINITY
            };
            on(first, second?, [back, ahead])
        }
        Shape::Through(Anchored::Channel) => on(first, second?, [0.0, 1.0]),
        Shape::Through(Anchored::Rectangle) => {
            let second = second?;
            let (left, right) = (first.x.min(second.x), first.x.max(second.x));
            let edge = |y: f32| on(pos2(left, y), pos2(right, y), [0.0, 1.0]);
            edge(first.y.min(second.y)).or_else(|| edge(first.y.max(second.y)))
        }
    };
    found.or_else(beside)
}

/// The part inside `area` of the line `from + t * (to - from)`, for `t` in
/// `reach`.
fn visible(from: Px, to: Px, reach: [f32; 2], area: PxRect) -> Option<[Px; 2]> {
    let along = to - from;
    let [mut low, mut high] = reach;
    for (step, origin, min, max) in [
        (along.x, from.x, area.left(), area.right()),
        (along.y, from.y, area.top(), area.bottom()),
    ] {
        if step.abs() <= f32::EPSILON {
            if origin < min || origin > max {
                return None;
            }
            continue;
        }
        let (a, b) = ((min - origin) / step, (max - origin) / step);
        low = low.max(a.min(b));
        high = high.min(a.max(b));
    }
    (low <= high && low.is_finite() && high.is_finite())
        .then(|| [from + along * low, from + along * high])
}

pub fn project(drawing: &crate::Drawing<DrawingTool>) -> Result<Geometry, Unavailable> {
    if drawing.foreign_market {
        return Err(Unavailable::OutsideTimeDomain);
    }
    let shape = shape(drawing.tool.id()).ok_or(Unavailable::UnsupportedDrawing)?;
    // A level that runs edge to edge keeps its exact price when its anchor's
    // bar is off the loaded series; everything else is placed in time.
    if drawing.off_series && shape != (Shape::Level { left: true }) {
        return Err(Unavailable::OutsideTimeDomain);
    }
    let point = |point: &crate::ChartPoint| Point {
        coordinate: f64::from(point.bar),
        price: point.price,
    };
    let [first, rest @ ..] = drawing.points.as_slice() else {
        return Err(Unavailable::InvalidGeometry);
    };
    let anchored = match shape {
        Shape::Level { left } => {
            // A second point one bar on gives the flat line a direction.
            let first = point(first);
            return Ok(Geometry::Line(Line {
                first,
                second: Point {
                    coordinate: first.coordinate + 1.0,
                    price: first.price,
                },
                extend_left: left,
                extend_right: true,
            }));
        }
        Shape::Through(anchored) => anchored,
    };
    let [second, rest @ ..] = rest else {
        return Err(Unavailable::InvalidGeometry);
    };
    let mut line = Line {
        first: point(first),
        second: point(second),
        extend_left: false,
        extend_right: false,
    };
    match anchored {
        Anchored::Line(reach) => {
            let backwards = line.second.coordinate < line.first.coordinate;
            line.extend_left = reach == Reach::Both || (reach == Reach::PastSecond && backwards);
            line.extend_right = reach == Reach::Both || (reach == Reach::PastSecond && !backwards);
            Ok(Geometry::Line(line))
        }
        Anchored::Rectangle => {
            let (mut first, mut second) = (point(first), point(second));
            if first.coordinate > second.coordinate {
                std::mem::swap(&mut first, &mut second);
            }
            if let Some(payload) = drawing
                .payload
                .as_any()
                .downcast_ref::<crate::RectanglePayload>()
            {
                if payload.extend_left {
                    first.coordinate = -f64::MAX;
                }
                if payload.extend_right {
                    second.coordinate = f64::MAX;
                }
            }
            Ok(Geometry::Rectangle { first, second })
        }
        Anchored::Channel => {
            let third = rest.first().ok_or(Unavailable::InvalidGeometry)?;
            if let Some(payload) = drawing
                .payload
                .as_any()
                .downcast_ref::<crate::ChannelPayload>()
            {
                // The painter extends past the first and second anchors, so a
                // channel drawn leftwards reaches the other way in time.
                let flags = (payload.extend_left, payload.extend_right);
                let backwards = line.second.coordinate < line.first.coordinate;
                (line.extend_left, line.extend_right) =
                    if backwards { (flags.1, flags.0) } else { flags };
            }
            let span = line.second.coordinate - line.first.coordinate;
            if span == 0.0 {
                return Err(Unavailable::InvalidGeometry);
            }
            let base = line.first.price
                + (f64::from(third.bar) - line.first.coordinate)
                    * (line.second.price - line.first.price)
                    / span;
            Ok(Geometry::Channel {
                line,
                offset: third.price - base,
            })
        }
    }
}

#[cfg(test)]
#[path = "alerts_tests.rs"]
mod alerts_tests;
