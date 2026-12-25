//! `draw.circle(key, { at, radius, color, filled })`: a circle around a
//! point.

use super::{Field, Kind};
use crate::objects::Shape;

pub(super) const KIND: Kind = Kind {
    name: "circle",
    fields: &[
        ("at", Field::Point),
        (
            "radius",
            Field::Number {
                min: 1.0,
                max: 50.0,
                default: 4.0,
            },
        ),
        ("color", Field::Color("#2196F3FF")),
        ("filled", Field::Bool(true)),
    ],
    shape: |spec| {
        Some(Shape::Circle {
            at: spec.point("at")?,
            radius: spec.number("radius")? as f32,
            color: spec.color("color")?,
            filled: spec.flag("filled")?,
        })
    },
};
