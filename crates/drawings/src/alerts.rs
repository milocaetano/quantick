//! Pure drawing projections for the reusable alert observer.
use quantick_alerts::{Geometry, Line, Point, TargetKind, Unavailable};

/// Every alert fact a pane's drawings supply, in drawing order, borrowed.
/// Named, not `impl Iterator`, so an object-safe observer can take it.
pub struct Facts<'a, T = crate::DrawingTool> {
    drawings: std::slice::Iter<'a, crate::Drawing<T>>,
    key: Option<&'a quantick_workspace::market_settings::DrawingKey>,
}

impl<'a, T: crate::ToolCatalog> Iterator for Facts<'a, T> {
    type Item = quantick_alerts::observer::Drawing<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let key = self.key;
        self.drawings.find_map(|drawing| fact(drawing, key))
    }
}

impl<T: crate::ToolCatalog> crate::Drawings<T> {
    /// The alert facts of these drawings under the pane's market `key`.
    pub fn alert_facts<'a>(
        &'a self,
        key: Option<&'a quantick_workspace::market_settings::DrawingKey>,
    ) -> Facts<'a, T> {
        Facts {
            drawings: self.items().iter(),
            key,
        }
    }
}

/// Supply mirror provenance from the existing durable drawing owner contract.
pub fn fact<'a, T: crate::ToolCatalog>(
    drawing: &'a crate::Drawing<T>,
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

pub fn project<T: crate::ToolCatalog>(
    drawing: &crate::Drawing<T>,
) -> Result<Geometry, Unavailable> {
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
                line.extend_left = payload.extend_left;
                line.extend_right = payload.extend_right;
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
