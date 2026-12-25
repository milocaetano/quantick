//! `draw.box(key, { from, to, border, fill })`: a rectangle between two
//! corners.

use super::{Field, Kind};
use crate::objects::Shape;

pub(super) const KIND: Kind = Kind {
    name: "box",
    fields: &[
        ("from", Field::Point),
        ("to", Field::Point),
        ("border", Field::Color("#2196F3FF")),
        ("fill", Field::Color("#2196F333")),
    ],
    shape: |spec| {
        Some(Shape::Box {
            from: spec.point("from")?,
            to: spec.point("to")?,
            border: spec.color("border")?,
            fill: spec.color("fill")?,
        })
    },
};
