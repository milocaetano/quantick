//! `draw.text(key, { at, text, color, size, anchor })`: a text at a point.

use super::{Field, Kind};
use crate::objects::{Shape, TextAnchor, TextSize};

pub(super) const KIND: Kind = Kind {
    name: "text",
    fields: &[
        ("at", Field::Point),
        ("text", Field::Text),
        ("color", Field::Color("#9598A1FF")),
        ("size", Field::Choice(&["normal", "small", "large"])),
        ("anchor", Field::Choice(&["center", "above", "below"])),
    ],
    shape: |spec| {
        Some(Shape::Text {
            at: spec.point("at")?,
            text: spec.text("text")?.to_owned(),
            color: spec.color("color")?,
            size: match spec.text("size")? {
                "small" => TextSize::Small,
                "large" => TextSize::Large,
                _ => TextSize::Normal,
            },
            anchor: match spec.text("anchor")? {
                "above" => TextAnchor::Above,
                "below" => TextAnchor::Below,
                _ => TextAnchor::Center,
            },
        })
    },
};
