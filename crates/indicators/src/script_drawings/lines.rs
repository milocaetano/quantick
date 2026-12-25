//! `draw.line(key, { from, to, color, width, dashed })`: a segment between
//! two points.

use super::{Field, Kind};
use crate::objects::Shape;

pub(super) const KIND: Kind = Kind {
    name: "line",
    fields: &[
        ("from", Field::Point),
        ("to", Field::Point),
        ("color", Field::Color("#2196F3FF")),
        (
            "width",
            Field::Number {
                min: 0.5,
                max: 10.0,
                default: 1.0,
            },
        ),
        ("dashed", Field::Bool(false)),
    ],
    shape: |spec| {
        Some(Shape::Line {
            from: spec.point("from")?,
            to: spec.point("to")?,
            color: spec.color("color")?,
            width: spec.number("width")? as f32,
            dashed: spec.flag("dashed")?,
        })
    },
};
