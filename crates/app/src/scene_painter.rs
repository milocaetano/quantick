//! The one scene painter: each `ScenePrim` a headless builder emitted becomes
//! one egui shape at the origin it is handed. Layout, text and colour were
//! decided headlessly; this only resolves a theme role to the theme's colour
//! and a font role to the theme's font, and measures text for the builders.

use eframe::egui::epaint::{Vertex, WHITE_UV};
use eframe::egui::{self, Align2, Color32, Painter, Pos2, Rect, Shape, vec2};
use quantick_appearance::scene::{Align, Ink, Mesh, ScenePrim, Stroke, TextMeasure};
use quantick_appearance::{FontRole, PremultipliedRgba};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::flow_scene::ClippedScene;

use crate::theme::Palette;

pub(crate) fn paint(painter: &Painter, origin: Pos2, prims: &[ScenePrim], palette: &Palette) {
    let at = |[x, y]: [f32; 2]| origin + vec2(x, y);
    let rect = |[left, top, right, bottom]: [f32; 4]| {
        Rect::from_min_max(at([left, top]), at([right, bottom]))
    };
    let stroke = |stroke: &Stroke| egui::Stroke::new(stroke.width, color(palette, stroke.ink));
    for prim in prims {
        match prim {
            ScenePrim::Rect(bounds, radius, ink) => {
                painter.rect_filled(rect(*bounds), *radius, color(palette, *ink));
            }
            ScenePrim::RectStroke(bounds, radius, line) => {
                painter.rect_stroke(rect(*bounds), *radius, stroke(line));
            }
            ScenePrim::Text(run) => {
                let anchor = match run.align {
                    Align::Left => Align2::LEFT_CENTER,
                    Align::Centre => Align2::CENTER_CENTER,
                    Align::Right => Align2::RIGHT_CENTER,
                    Align::TopLeft => Align2::LEFT_TOP,
                    Align::RightTop => Align2::RIGHT_TOP,
                    Align::RightBottom => Align2::RIGHT_BOTTOM,
                };
                let font = palette.font_at(run.font, run.size);
                painter.text(at(run.at), anchor, &run.text, font, color(palette, run.ink));
            }
            ScenePrim::Line(points, line) => {
                let points = points.iter().map(|point| at(*point)).collect();
                painter.add(Shape::line(points, stroke(line)));
            }
            ScenePrim::Segment([from, to], line) => {
                painter.line_segment([at(*from), at(*to)], stroke(line));
            }
            ScenePrim::Circle(centre, radius, ink) => {
                painter.circle_filled(at(*centre), *radius, color(palette, *ink));
            }
            ScenePrim::Ring(centre, radius, line) => {
                painter.circle_stroke(at(*centre), *radius, stroke(line));
            }
            ScenePrim::Mesh(mesh) => {
                painter.add(mesh_shape(origin, mesh, mesh.indices.clone()));
            }
        }
    }
}

/// Paint each scene inside its own clip, under the window's theme.
pub(crate) fn paint_clipped(painter: &Painter, scenes: impl IntoIterator<Item = ClippedScene>) {
    let palette = crate::theme::get(painter.ctx());
    for scene in scenes {
        let clip = painter.with_clip_rect(egui_rect(scene.clip));
        for prim in scene.prims {
            // A frame's meshes are the large prims: hand their indices over
            // instead of copying them.
            if let ScenePrim::Mesh(mut mesh) = prim {
                let indices = std::mem::take(&mut mesh.indices);
                clip.add(mesh_shape(Pos2::ZERO, &mesh, indices));
            } else {
                paint(&clip, Pos2::ZERO, std::slice::from_ref(&prim), &palette);
            }
        }
    }
}

/// A mesh prim as one egui mesh over `indices`.
fn mesh_shape(origin: Pos2, mesh: &Mesh, indices: Vec<u32>) -> Shape {
    let vertices = mesh.vertices.iter().map(|(point, rgba)| Vertex {
        pos: origin + vec2(point[0], point[1]),
        uv: WHITE_UV,
        color: color_of_rgba(*rgba),
    });
    Shape::mesh(egui::Mesh {
        indices,
        vertices: vertices.collect(),
        ..egui::Mesh::default()
    })
}

fn egui_rect(rect: FlowRect) -> Rect {
    Rect::from_min_max(
        Pos2::new(rect.left, rect.top),
        Pos2::new(rect.right, rect.bottom),
    )
}

fn color(palette: &Palette, ink: Ink) -> Color32 {
    match ink {
        Ink::Token(token, opacity) => palette.get(token).gamma_multiply(opacity),
        Ink::Rgba(rgba) => color_of_rgba(rgba),
    }
}

fn color_of_rgba(rgba: PremultipliedRgba) -> Color32 {
    let [r, g, b, a] = rgba.to_array();
    Color32::from_rgba_premultiplied(r, g, b, a)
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
