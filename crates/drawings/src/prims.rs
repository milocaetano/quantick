//! A [`MarkScene`] as the window's one scene painter takes it: each
//! [`MarkShape`] becomes one [`ScenePrim`], every colour fixed bytes, and bare
//! text gets the ink this theme's canvas asks for, behind it a backing rect
//! where a Light surface finds it too faint. Text on a drawing's own plate keeps the ink it chose.

use quantick_appearance::scene::{self, FixedFont, FixedRun, Ink, ScenePrim};
use quantick_appearance::{ResolvedTheme, Token};

use crate::color::TRANSPARENT;
use crate::text::{FontFamily, FontSpec, TextAppearance, TextFormat, TextMetrics};
use crate::{Align, Align2, MarkScene, MarkShape, Px, Stroke};

/// The corner radius of a bare label's backing, and how far it reaches
/// past the words on every side.
const BACKING_PX: f32 = 2.0;

impl MarkScene {
    /// This scene as paint, in painting order. `theme` is the surface the
    /// scene paints on; `fonts` sizes a label that needs a backing.
    #[must_use]
    pub fn prims(&self, theme: &ResolvedTheme, fonts: &dyn TextMetrics) -> Vec<ScenePrim> {
        let mut out = Vec::with_capacity(self.shapes.len());
        for shape in &self.shapes {
            push(&mut out, shape, theme, fonts);
        }
        out
    }
}

fn push(
    out: &mut Vec<ScenePrim>,
    shape: &MarkShape,
    theme: &ResolvedTheme,
    fonts: &dyn TextMetrics,
) {
    match shape {
        MarkShape::NoteText {
            at,
            text,
            format,
            color,
        } => out.push(ScenePrim::FixedText(FixedRun {
            at: point(*at),
            text: text.clone(),
            ink: Ink::Rgba(*color),
            align: scene::Align::TopLeft,
            font: format.fixed_font(),
            wrap: format.appearance.wrap_width_px,
        })),
        MarkShape::Line { from, to, stroke } => {
            out.push(ScenePrim::Segment(
                [point(*from), point(*to)],
                line(*stroke),
            ));
        }
        MarkShape::Path {
            points,
            closed,
            fill,
            stroke,
        } => {
            let points = points.iter().copied().map(point).collect();
            // A fill paints only the interior of a closed path; no tool fills
            // an open one (`MarkShape::line` leaves it transparent).
            debug_assert!(
                *closed || *fill == TRANSPARENT,
                "an open path is never filled"
            );
            out.push(if *closed {
                ScenePrim::OutlinedPolygon(points, Ink::Rgba(*fill), line(*stroke))
            } else {
                ScenePrim::Line(points, line(*stroke))
            });
        }
        MarkShape::DashedLine {
            points,
            stroke,
            dash_px,
            gap_px,
        } => out.push(ScenePrim::Dashed(
            points.iter().copied().map(point).collect(),
            line(*stroke),
            *dash_px,
            *gap_px,
        )),
        MarkShape::Rect {
            rect,
            rounding_px,
            fill,
            stroke,
        } => {
            let bounds = [rect.left, rect.top, rect.right, rect.bottom];
            out.push(if *stroke == Stroke::NONE {
                ScenePrim::Rect(bounds, *rounding_px, Ink::Rgba(*fill))
            } else if *fill == TRANSPARENT {
                ScenePrim::RectStroke(bounds, *rounding_px, line(*stroke))
            } else {
                ScenePrim::Plate(
                    bounds,
                    [*rounding_px; 4],
                    Ink::Rgba(*fill),
                    Some(line(*stroke)),
                )
            });
        }
        MarkShape::Circle {
            center,
            radius_px,
            fill,
            stroke,
        } => {
            let center = point(*center);
            out.push(if *stroke == Stroke::NONE {
                ScenePrim::Circle(center, *radius_px, Ink::Rgba(*fill))
            } else if *fill == TRANSPARENT {
                ScenePrim::Ring(center, *radius_px, line(*stroke))
            } else {
                ScenePrim::OutlinedCircle(center, *radius_px, Ink::Rgba(*fill), line(*stroke))
            });
        }
        MarkShape::Text {
            at,
            anchor,
            text,
            font,
            color,
            on_plate,
        } => {
            // A theme without label plates writes bare, legible ink and
            // never backs it; one with plates may back low-contrast text.
            let ink = if *on_plate {
                *color
            } else {
                theme.drawing_text_ink(*color)
            };
            if !*on_plate
                && theme.drawing_label_plates
                && let Some(backing) = theme.drawing_text_backing(ink, theme.color(Token::Canvas))
            {
                let words = anchor.anchor_size(*at, fonts.size(text, *font));
                let plate = words.expand(BACKING_PX);
                out.push(ScenePrim::Rect(
                    [plate.min.x, plate.min.y, plate.max.x, plate.max.y],
                    BACKING_PX,
                    Ink::Rgba(backing),
                ));
            }
            out.push(ScenePrim::FixedText(FixedRun {
                at: point(*at),
                text: text.clone(),
                ink: Ink::Rgba(ink),
                align: align(*anchor),
                font: TextFormat {
                    font: *font,
                    appearance: TextAppearance::default(),
                }
                .fixed_font(),
                wrap: None,
            }));
        }
    }
}

impl TextFormat {
    /// The face this format sets its text in, which no theme scales.
    #[must_use]
    pub fn fixed_font(self) -> FixedFont {
        let FontSpec { size_px, family } = self.font;
        FixedFont {
            family: match family {
                FontFamily::Proportional => quantick_appearance::FontFamily::Proportional,
                FontFamily::Monospace => quantick_appearance::FontFamily::Monospace,
            },
            size: size_px,
            bold: self.appearance.bold,
            italic: self.appearance.italic,
        }
    }
}

fn point(at: Px) -> [f32; 2] {
    [at.x, at.y]
}

fn line(stroke: Stroke) -> scene::Stroke {
    scene::Stroke {
        width: stroke.width,
        ink: Ink::Rgba(stroke.color),
    }
}

fn align(Align2([x, y]): Align2) -> scene::Align {
    match (x, y) {
        (Align::Min, Align::Min) => scene::Align::TopLeft,
        (Align::Center, Align::Min) => scene::Align::TopCentre,
        (Align::Max, Align::Min) => scene::Align::TopRight,
        (Align::Min, Align::Center) => scene::Align::Left,
        (Align::Center, Align::Center) => scene::Align::Centre,
        (Align::Max, Align::Center) => scene::Align::Right,
        (Align::Min, Align::Max) => scene::Align::BottomLeft,
        (Align::Center, Align::Max) => scene::Align::BottomCentre,
        (Align::Max, Align::Max) => scene::Align::BottomRight,
    }
}

#[cfg(test)]
#[path = "prims_tests.rs"]
mod prims_tests;
