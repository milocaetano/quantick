//! The one scene painter: each `ScenePrim` a headless builder emitted becomes
//! one egui shape at the origin it is handed. Layout, text and colour were
//! decided headlessly; this only resolves a theme role to the theme's colour
//! and a font role to the theme's font, and measures text for the builders.

use std::sync::Arc;

use eframe::egui::epaint::{CornerRadiusF32, RectShape, Vertex, WHITE_UV};
use eframe::egui::layers::ShapeIdx;
use eframe::egui::{
    self, Align2, Color32, Galley, Painter, Pos2, Rect, Shape, StrokeKind, pos2, vec2,
};
use quantick_appearance::FontRole;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::{self, Align, Ink, ScenePrim, Stroke, TextMeasure};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_scene::SceneLayer;

use crate::theme::{self, Palette};

pub(crate) fn paint(painter: &Painter, origin: Pos2, prims: &[ScenePrim], palette: &Palette) {
    painter.extend(shapes(painter, origin, prims, palette));
}

/// [`paint`] less what stands wholly outside `painter`'s clip: a scene laid
/// once per side of a pane leaves each mark once.
pub(crate) fn paint_inside(painter: &Painter, prims: &[ScenePrim], palette: &Palette) {
    let shapes = shapes(painter, Pos2::ZERO, prims, palette).into_iter();
    let clip = painter.clip_rect();
    painter.extend(shapes.filter(|shape| shape.visual_bounding_rect().intersects(clip)));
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
    let stroke = |stroke: &Stroke| egui::Stroke::new(stroke.width, color(palette, stroke.ink));
    let mut shapes = Vec::with_capacity(prims.len());
    let galley = |pos: Pos2, galley: Arc<Galley>, ink: Color32| {
        (!galley.is_empty()).then(|| Shape::galley(pos, galley, ink))
    };
    for prim in prims {
        let shape = match prim {
            ScenePrim::Text(run) => {
                let font = palette.font_at(run.font, run.size);
                let ink = color(palette, run.ink);
                let laid = painter.layout_no_wrap(run.text.clone(), font, ink);
                let corner = match run.align {
                    Align::InkCentre => at(run.at) - laid.mesh_bounds.center().to_vec2(),
                    align => anchor(align).anchor_size(at(run.at), laid.size()).min,
                };
                let Some(shape) = galley(corner, laid, ink) else {
                    continue;
                };
                shape
            }
            ScenePrim::Tag(tag) => {
                let ink = color(palette, tag.run.ink);
                let font = crate::drawings::text::fixed_font_id(tag.run.font);
                let laid = painter.layout_no_wrap(tag.run.text.clone(), font, ink);
                let [left, top, right, bottom] = tag.plate([laid.size().x, laid.size().y]);
                let bounds = [left, top, right, bottom];
                let edge = tag.edge;
                let fill = ScenePrim::Plate(bounds, [tag.rounding; 4], tag.fill, edge);
                shapes.extend(shape(origin, &fill, palette));
                let corner = at([left + tag.pad[0], (top + bottom - laid.size().y) / 2.0]);
                shapes.extend(galley(corner, laid, ink));
                continue;
            }
            ScenePrim::SpanRun(run) => {
                let font = palette.font_at(run.font, run.size);
                let mut job = egui::text::LayoutJob::default();
                for (text, ink) in &run.spans {
                    let format = egui::TextFormat::simple(font.clone(), color(palette, *ink));
                    job.append(text, 0.0, format);
                }
                let laid = painter.layout_job(job);
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                shapes.extend(galley(corner, laid, Color32::PLACEHOLDER));
                continue;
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
                let job = spans_layout_job(&spans.runs, spans.centred, palette);
                let laid = painter.layout_job(job);
                let Some(shape) = galley(at(spans.at), laid, Color32::PLACEHOLDER) else {
                    continue;
                };
                shape
            }
            ScenePrim::Dashed(points, line, dash, gap) => {
                let points: Vec<Pos2> = points.iter().map(|point| at(*point)).collect();
                shapes.extend(Shape::dashed_line(&points, stroke(line), *dash, *gap));
                continue;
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
            ScenePrim::FixedText(run) => {
                let ink = color(palette, run.ink);
                let job = egui::text::LayoutJob::simple(
                    run.text.clone(),
                    crate::drawings::text::fixed_font_id(run.font),
                    ink,
                    run.wrap.unwrap_or(f32::INFINITY),
                );
                let laid = painter.ctx().fonts_mut(|fonts| fonts.layout_job(job));
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                let Some(shape) = galley(corner, laid, ink) else {
                    continue;
                };
                shape
            }
            ScenePrim::RotatedText(run, angle) => {
                let ink = color(palette, run.ink);
                let laid = painter.layout_no_wrap(
                    run.text.clone(),
                    crate::drawings::text::fixed_font_id(run.font),
                    ink,
                );
                if laid.is_empty() {
                    continue;
                }
                let corner = anchor(run.align).anchor_size(at(run.at), laid.size()).min;
                egui::epaint::TextShape::new(corner, laid, ink)
                    .with_angle(*angle)
                    .into()
            }
            prim => {
                let Some(shape) = self::shape(origin, prim, palette) else {
                    continue;
                };
                shape
            }
        };
        shapes.push(shape);
    }
    shapes
}

/// Paint `prims` into `slot`, reserved by [`reserve`] before the widget
/// over it: an underlay is fills only, so any other prim is skipped.
pub(crate) fn paint_under(
    painter: &Painter,
    slot: ShapeIdx,
    origin: Pos2,
    prims: &[ScenePrim],
    palette: &Palette,
) {
    let fills = prims.iter().filter_map(|prim| match prim {
        ScenePrim::Rect([left, top, right, bottom], radius, ink) => {
            let bounds =
                Rect::from_min_max(origin + vec2(*left, *top), origin + vec2(*right, *bottom));
            let fill = RectShape::filled(bounds, *radius, color(palette, *ink));
            Some(Shape::from(fill))
        }
        other => {
            debug_assert!(false, "an underlay is plain fills, not {other:?}");
            None
        }
    });
    let mut fills: Vec<Shape> = fills.collect();
    let fill = if fills.len() == 1 {
        fills.remove(0)
    } else {
        Shape::Vec(fills)
    };
    painter.set(slot, fill);
}

/// A slot under what is added next, which [`paint_under`] fills once the
/// widget over it has answered the pointer.
pub(crate) fn reserve(painter: &Painter) -> ShapeIdx {
    painter.add(Shape::Noop)
}

/// Fill `slot`, reserved earlier, with `prims`: shapes only, so a builder can
/// paint under what was added after the slot. Text needs the painter's fonts
/// and is not placed here.
pub(crate) fn set(painter: &Painter, slot: ShapeIdx, prims: &[ScenePrim], palette: &Palette) {
    let shapes = prims
        .iter()
        .filter_map(|prim| shape(Pos2::ZERO, prim, palette));
    painter.set(slot, Shape::Vec(shapes.collect()));
}

/// One prim as one egui shape at `origin`, for every prim that needs no font
/// and is a single shape.
fn shape(origin: Pos2, prim: &ScenePrim, palette: &Palette) -> Option<Shape> {
    let at = |[x, y]: [f32; 2]| origin + vec2(x, y);
    let rect = |[left, top, right, bottom]: [f32; 4]| {
        Rect::from_min_max(at([left, top]), at([right, bottom]))
    };
    let stroke = |stroke: &Stroke| egui::Stroke::new(stroke.width, color(palette, stroke.ink));
    let points = |points: &[[f32; 2]]| points.iter().map(|point| at(*point)).collect();
    Some(match prim {
        ScenePrim::Rect(bounds, radius, ink) => {
            RectShape::filled(rect(*bounds), *radius, color(palette, *ink)).into()
        }
        ScenePrim::RectStroke(bounds, radius, line) => {
            RectShape::stroke(rect(*bounds), *radius, stroke(line), StrokeKind::Middle).into()
        }
        ScenePrim::Plate(bounds, [nw, ne, sw, se], ink, edge) => {
            let rounding = CornerRadiusF32 {
                nw: *nw,
                ne: *ne,
                sw: *sw,
                se: *se,
            };
            let (bounds, fill) = (rect(*bounds), color(palette, *ink));
            match edge {
                Some(line) => {
                    RectShape::new(bounds, rounding, fill, stroke(line), StrokeKind::Middle)
                }
                None => RectShape::filled(bounds, rounding, fill),
            }
            .into()
        }
        ScenePrim::Polygon(at, ink) => {
            Shape::convex_polygon(points(at), color(palette, *ink), egui::Stroke::NONE)
        }
        ScenePrim::OutlinedPolygon(at, ink, line) => {
            Shape::convex_polygon(points(at), color(palette, *ink), stroke(line))
        }
        ScenePrim::Line(at, line) => Shape::line(points(at), stroke(line)),
        ScenePrim::Segment([from, to], line) => {
            Shape::line_segment([at(*from), at(*to)], stroke(line))
        }
        ScenePrim::Circle(centre, radius, ink) => {
            Shape::circle_filled(at(*centre), *radius, color(palette, *ink))
        }
        ScenePrim::Ring(centre, radius, line) => {
            Shape::circle_stroke(at(*centre), *radius, stroke(line))
        }
        ScenePrim::BlurredRect(bounds, radius, ink, blur) => {
            RectShape::filled(rect(*bounds), *radius, color(palette, *ink))
                .with_blur_width(*blur)
                .into()
        }
        ScenePrim::OutlinedCircle(centre, radius, ink, line) => egui::epaint::CircleShape {
            center: at(*centre),
            radius: *radius,
            fill: color(palette, *ink),
            stroke: stroke(line),
        }
        .into(),
        ScenePrim::Mesh(mesh) => Shape::mesh(egui_mesh(mesh, origin)),
        ScenePrim::Text(_)
        | ScenePrim::SpanRun(_)
        | ScenePrim::FixedText(_)
        | ScenePrim::RotatedText(..)
        | ScenePrim::FittedText(..)
        | ScenePrim::Spans(_)
        | ScenePrim::Dashed(..)
        | ScenePrim::Tag(_)
        | ScenePrim::Quads(_) => return None,
    })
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

impl EguiRect for PixelRect {
    fn egui(self) -> Rect {
        crate::drawings::egui_rect(self.into())
    }
}

/// An egui box as the pane's stored geometry.
pub(crate) fn pixel_rect(rect: Rect) -> PixelRect {
    crate::drawings::px_rect(rect).into()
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

/// An egui box as a builder's `[left, top, right, bottom]`.
pub(crate) fn bounds(rect: Rect) -> [f32; 4] {
    boxed(rect)
}

/// An egui box as a scene's `[left, top, right, bottom]`.
pub(crate) fn boxed(rect: Rect) -> [f32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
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

pub(crate) fn anchor(align: Align) -> Align2 {
    match align {
        Align::Left => Align2::LEFT_CENTER,
        Align::Centre | Align::InkCentre => Align2::CENTER_CENTER,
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

fn spans_layout_job(
    runs: &[scene::Span],
    centred: bool,
    palette: &Palette,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for run in runs {
        let font_id = palette.font_at(run.font, run.size);
        let extra_letter_spacing = if run.letter_spacing == 0.0 {
            0.0
        } else {
            run.letter_spacing * font_id.size / run.size
        };
        let format = egui::TextFormat {
            font_id,
            color: color(palette, run.ink),
            italics: run.italics,
            extra_letter_spacing,
            valign: if centred {
                egui::Align::Center
            } else {
                egui::TextFormat::default().valign
            },
            ..Default::default()
        };
        job.append(&run.text, run.leading_space, format);
    }
    job
}

/// The theme's fonts as laid out by this context, measuring for a builder.
pub(crate) struct FontMeasure<'a>(pub(crate) &'a egui::Context, pub(crate) &'a Palette);

impl TextMeasure for FontMeasure<'_> {
    fn measure(&self, text: &str, font: FontRole, size: f32) -> [f32; 2] {
        let font = self.1.font_at(font, size);
        let galley = self
            .0
            .fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER));
        galley.size().into()
    }

    fn measure_spans(&self, runs: &[scene::Span], centred: bool) -> [f32; 2] {
        let job = spans_layout_job(runs, centred, self.1);
        let galley = self.0.fonts_mut(|fonts| fonts.layout_job(job));
        galley.size().into()
    }
}
