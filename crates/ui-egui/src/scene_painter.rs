//! The one scene painter: each `ScenePrim` a headless builder emitted becomes
//! one egui shape at the origin it is handed. Layout, text and colour were
//! decided headlessly; this only resolves a theme role to the theme's colour
//! and a font role to the theme's font, and measures text for the builders.

use eframe::egui::epaint::{Vertex, WHITE_UV};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, Galley, Painter, Pos2, Rect, Shape, pos2, vec2};
use quantick_appearance::FontRole;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::{self, Align, Ink, ScenePrim, Stroke, TextMeasure};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::indicator_scene::SceneLayer;

use crate::theme::{self, Palette};

pub(crate) fn paint(painter: &Painter, origin: Pos2, prims: &[ScenePrim], palette: &Palette) {
    painter.extend(shapes(painter, origin, prims, palette));
}

/// The shapes [`paint`] adds, for a caller that places them itself; text is
/// laid out in `painter`'s fonts.
pub(crate) fn shapes(
    painter: &Painter,
    origin: Pos2,
    prims: &[ScenePrim],
    palette: &Palette,
) -> Vec<Shape> {
    let at = |[x, y]: [f32; 2]| origin + vec2(x, y);
    let rect = |[left, top, right, bottom]: [f32; 4]| {
        Rect::from_min_max(at([left, top]), at([right, bottom]))
    };
    let stroke = |stroke: &Stroke| egui::Stroke::new(stroke.width, color(palette, stroke.ink));
    let mut shapes = Vec::with_capacity(prims.len());
    let galley = |pos: Pos2, galley: Arc<Galley>, ink: Color32| {
        (!galley.is_empty()).then(|| Shape::galley(pos, galley, ink))
    };
    for prim in prims {
        let shape = match prim {
            ScenePrim::Rect(bounds, radius, ink) => {
                Shape::rect_filled(rect(*bounds), *radius, color(palette, *ink))
            }
            ScenePrim::EndsRect(bounds, [top, bottom], ink) => {
                let rounding = egui::Rounding {
                    nw: *top,
                    ne: *top,
                    sw: *bottom,
                    se: *bottom,
                };
                Shape::rect_filled(rect(*bounds), rounding, color(palette, *ink))
            }
            ScenePrim::RectStroke(bounds, radius, line) => {
                Shape::rect_stroke(rect(*bounds), *radius, stroke(line))
            }
            ScenePrim::Text(run) => {
                let font = palette.font_at(run.font, run.size);
                let ink = color(palette, run.ink);
                let laid = painter.layout_no_wrap(run.text.clone(), font, ink);
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                let Some(shape) = galley(corner, laid, ink) else {
                    continue;
                };
                shape
            }
            ScenePrim::FittedText(run, width) => {
                let font = palette.font_at(run.font, run.size);
                let ink = color(palette, run.ink);
                let laid = theme::fitted_galley(painter, run.text.clone(), font, ink, *width);
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                let Some(shape) = galley(corner, laid, ink) else {
                    continue;
                };
                shape
            }
            ScenePrim::Spans(spans) => {
                let mut job = egui::text::LayoutJob::default();
                for run in &spans.runs {
                    let format = egui::TextFormat {
                        font_id: palette.font_at(run.font, run.size),
                        color: color(palette, run.ink),
                        valign: if spans.centred {
                            egui::Align::Center
                        } else {
                            egui::TextFormat::default().valign
                        },
                        ..Default::default()
                    };
                    job.append(&run.text, 0.0, format);
                }
                let laid = painter.layout_job(job);
                let Some(shape) = galley(at(spans.at), laid, Color32::PLACEHOLDER) else {
                    continue;
                };
                shape
            }
            ScenePrim::Polygon(points, ink) => {
                let points = points.iter().map(|point| at(*point)).collect();
                let fill = color(palette, *ink);
                Shape::convex_polygon(points, fill, egui::Stroke::NONE)
            }
            ScenePrim::OutlinedPolygon(points, ink, line) => {
                let points = points.iter().map(|point| at(*point)).collect();
                Shape::convex_polygon(points, color(palette, *ink), stroke(line))
            }
            ScenePrim::Dashed(points, line, dash, gap) => {
                let points: Vec<Pos2> = points.iter().map(|point| at(*point)).collect();
                shapes.extend(Shape::dashed_line(&points, stroke(line), *dash, *gap));
                continue;
            }
            ScenePrim::Line(points, line) => {
                let points = points.iter().map(|point| at(*point)).collect();
                Shape::line(points, stroke(line))
            }
            ScenePrim::Segment([from, to], line) => Shape::LineSegment {
                points: [at(*from), at(*to)],
                stroke: stroke(line).into(),
            },
            ScenePrim::Circle(centre, radius, ink) => {
                Shape::circle_filled(at(*centre), *radius, color(palette, *ink))
            }
            ScenePrim::Ring(centre, radius, line) => {
                Shape::circle_stroke(at(*centre), *radius, stroke(line))
            }
            ScenePrim::Quads(quads) => {
                let mut mesh = egui::Mesh::default();
                mesh.vertices.reserve(quads.0.len() * 4);
                mesh.indices.reserve(quads.0.len() * 6);
                for quad in &quads.0 {
                    let [x0, y0, x1, y1] = quad.rect;
                    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
                    let (left, right) = (
                        color(palette, Ink::Rgba(quad.left)),
                        color(palette, Ink::Rgba(quad.right)),
                    );
                    let vertex = |point: [f32; 2], color| Vertex {
                        pos: at(point),
                        uv: WHITE_UV,
                        color,
                    };
                    mesh.vertices.extend_from_slice(&[
                        vertex([x0, y0], left),
                        vertex([x1, y0], right),
                        vertex([x1, y1], right),
                        vertex([x0, y1], left),
                    ]);
                    mesh.indices.extend_from_slice(&[
                        base,
                        base + 1,
                        base + 2,
                        base,
                        base + 2,
                        base + 3,
                    ]);
                }
                Shape::mesh(mesh)
            }
            ScenePrim::Mesh(mesh) => Shape::mesh(egui_mesh(mesh, origin)),
            ScenePrim::OutlinedRect(bounds, radius, ink, line) => {
                Shape::Rect(egui::epaint::RectShape::new(
                    rect(*bounds),
                    *radius,
                    color(palette, *ink),
                    stroke(line),
                ))
            }
            ScenePrim::OutlinedCircle(centre, radius, ink, line) => {
                Shape::Circle(egui::epaint::CircleShape {
                    center: at(*centre),
                    radius: *radius,
                    fill: color(palette, *ink),
                    stroke: stroke(line),
                })
            }
            ScenePrim::FixedText(run) => {
                let ink = color(palette, run.ink);
                let job = egui::text::LayoutJob::simple(
                    run.text.clone(),
                    crate::drawings::text::fixed_font_id(run.font),
                    ink,
                    run.wrap.unwrap_or(f32::INFINITY),
                );
                let laid = painter.ctx().fonts(|fonts| fonts.layout_job(job));
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                let Some(shape) = galley(corner, laid, ink) else {
                    continue;
                };
                shape
            }
        };
        shapes.push(shape);
    }
    shapes
}

/// A scene mesh as egui's, moved to `origin`.
pub(crate) fn egui_mesh(mesh: &scene::Mesh, origin: Pos2) -> egui::Mesh {
    let vertices = mesh.vertices.iter().map(|(point, rgba)| Vertex {
        pos: origin + vec2(point[0], point[1]),
        uv: WHITE_UV,
        color: egui_color(*rgba),
    });
    egui::Mesh {
        indices: mesh.indices.clone(),
        vertices: vertices.collect(),
        ..egui::Mesh::default()
    }
}

/// A scene colour as egui's bytes.
pub(crate) fn egui_color(rgba: PremultipliedRgba) -> Color32 {
    let [r, g, b, a] = rgba.to_array();
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// A geometry box as egui's: the painters' side of the crossing.
pub(crate) trait EguiRect {
    fn egui(self) -> Rect;
}

impl EguiRect for FlowRect {
    fn egui(self) -> Rect {
        Rect::from_min_max(pos2(self.left, self.top), pos2(self.right, self.bottom))
    }
}

/// An egui box as the scene builders' geometry.
pub(crate) fn flow_rect(rect: Rect) -> FlowRect {
    FlowRect {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}

/// An egui colour as the bytes a scene carries, which paint back unchanged.
pub(crate) fn premultiplied(color: Color32) -> PremultipliedRgba {
    PremultipliedRgba::from_premultiplied(color.to_array())
}

/// Paint a pane's layers in order, each under its own clip and palette.
pub(crate) fn paint_layers(painter: &Painter, layers: &[SceneLayer]) {
    for layer in layers {
        let palette = if layer.axes {
            theme::axes(painter.ctx())
        } else {
            theme::get(painter.ctx())
        };
        let clip = layer
            .clip
            .map(|c| Rect::from_min_max(pos2(c.left, c.top), pos2(c.right, c.bottom)));
        let painter = clip.map_or_else(|| painter.clone(), |clip| painter.with_clip_rect(clip));
        paint(&painter, Pos2::ZERO, &layer.prims, &palette);
    }
}

fn anchor(align: Align) -> Align2 {
    match align {
        Align::Left => Align2::LEFT_CENTER,
        Align::Centre => Align2::CENTER_CENTER,
        Align::Right => Align2::RIGHT_CENTER,
        Align::TopLeft => Align2::LEFT_TOP,
        Align::TopRight => Align2::RIGHT_TOP,
        Align::BottomRight => Align2::RIGHT_BOTTOM,
        Align::BottomLeft => Align2::LEFT_BOTTOM,
        Align::TopCentre => Align2::CENTER_TOP,
        Align::BottomCentre => Align2::CENTER_BOTTOM,
    }
}

pub(crate) fn color(palette: &Palette, ink: Ink) -> Color32 {
    match ink {
        Ink::Token(token, opacity) => palette.get(token).gamma_multiply(opacity),
        Ink::Rgba(rgba) => egui_color(rgba),
    }
}

/// The theme's fonts as laid out by this context, measuring for a builder.
pub(crate) struct FontMeasure<'a>(pub(crate) &'a egui::Context, pub(crate) &'a Palette);

impl TextMeasure for FontMeasure<'_> {
    fn measure(&self, text: &str, font: FontRole, size: f32) -> [f32; 2] {
        let font = self.1.font_at(font, size);
        let galley = self
            .0
            .fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER));
        galley.size().into()
    }
}
