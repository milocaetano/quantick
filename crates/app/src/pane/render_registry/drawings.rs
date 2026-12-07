//! Drawing geometry consumes only the drawings owner, viewport and gesture readback.
//!
//! The tools paint headless [`MarkScene`]s; [`paint_scene`] is the one place
//! a scene becomes egui shapes, and [`TextFonts`] is how a tool sizes a label
//! with the window's fonts.
use super::super::{DrawPass, paint_placement_hint};
use super::{Contribution, Package};
use crate::{
    bands::{self, Band},
    drawings::{ChartPoint, DrawingBand, Drawings, MarkScene, egui_rect, pos, to_color32},
};
use eframe::egui;
use quantick_drawings::gesture::{DrawingProjection, SharedSource};
use quantick_drawings::{Align, Align2, FontFamily, FontSpec, MarkShape};
use smallvec::SmallVec;

pub(in crate::pane) use crate::drawings::text::TextFonts;

fn font_id(font: FontSpec) -> egui::FontId {
    match font.family {
        FontFamily::Proportional => egui::FontId::proportional(font.size_px),
        FontFamily::Monospace => egui::FontId::monospace(font.size_px),
    }
}

fn align(align: Align) -> egui::Align {
    match align {
        Align::Min => egui::Align::Min,
        Align::Center => egui::Align::Center,
        Align::Max => egui::Align::Max,
    }
}

fn stroke(stroke: quantick_drawings::Stroke) -> egui::Stroke {
    egui::Stroke::new(stroke.width, to_color32(stroke.color))
}

/// Paint `scene` through `painter`: each [`MarkShape`] becomes exactly the
/// egui shape the tool's own painter call made before the tools left `app`
/// (`drawings_scene_golden` holds the two to the same list).
pub(in crate::pane) fn paint_scene(painter: &egui::Painter, scene: &MarkScene) {
    let palette = crate::theme::get(painter.ctx());
    for shape in &scene.shapes {
        match shape {
            MarkShape::NoteText {
                at,
                text,
                format,
                color,
            } => {
                let color = to_color32(*color);
                let galley = crate::drawings::text::layout(painter.ctx(), text, *format, color);
                painter.galley(pos(*at), galley, color);
            }
            MarkShape::Line {
                from,
                to,
                stroke: line,
            } => {
                painter.line_segment([pos(*from), pos(*to)], stroke(*line));
            }
            MarkShape::Path {
                points,
                closed,
                fill,
                stroke: outline,
            } => {
                painter.add(egui::Shape::Path(egui::epaint::PathShape {
                    points: points.iter().copied().map(pos).collect(),
                    closed: *closed,
                    fill: to_color32(*fill),
                    stroke: stroke(*outline).into(),
                }));
            }
            MarkShape::DashedLine {
                points,
                stroke: line,
                dash_px,
                gap_px,
            } => {
                let points: Vec<egui::Pos2> = points.iter().copied().map(pos).collect();
                painter.add(egui::Shape::dashed_line(
                    &points,
                    stroke(*line),
                    *dash_px,
                    *gap_px,
                ));
            }
            MarkShape::Rect {
                rect,
                rounding_px,
                fill,
                stroke: outline,
            } => {
                painter.add(egui::epaint::RectShape::new(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left, rect.top),
                        egui::pos2(rect.right, rect.bottom),
                    ),
                    egui::Rounding::same(*rounding_px),
                    to_color32(*fill),
                    stroke(*outline),
                ));
            }
            MarkShape::Circle {
                center,
                radius_px,
                fill,
                stroke: outline,
            } => {
                painter.add(egui::epaint::CircleShape {
                    center: pos(*center),
                    radius: *radius_px,
                    fill: to_color32(*fill),
                    stroke: stroke(*outline),
                });
            }
            MarkShape::Text {
                at,
                anchor: Align2([x, y]),
                text,
                font,
                color,
                on_plate,
            } => {
                // A theme without label plates writes bare, legible ink and
                // never backs it; one with plates may back low-contrast text.
                // Text on the drawing's own plate keeps the ink it chose.
                let color = to_color32(if *on_plate {
                    *color
                } else {
                    palette.resolved.drawing_text_ink(*color)
                });
                let galley = painter.layout_no_wrap(text.clone(), font_id(*font), color);
                let rect =
                    egui::Align2([align(*x), align(*y)]).anchor_size(pos(*at), galley.size());
                if !*on_plate
                    && palette.resolved.drawing_label_plates
                    && let Some(backing) =
                        crate::drawings::text_backing(&palette, color, palette.canvas())
                {
                    painter.rect_filled(rect.expand(2.0), 2.0, backing);
                }
                painter.galley(rect.min, galley, color);
            }
        }
    }
}
pub(super) const PACKAGE: Package = Package {
    layers: &[quantick_layers::ChartLayer::Drawings],
    contributions: &[
        Contribution::Drawings(|view| view.objects()),
        Contribution::DrawingDraft(|view| view.draft()),
    ],
};
pub(in crate::pane) struct DrawingPass<'a> {
    pub painter: &'a egui::Painter,
    pub band: &'a Band,
    pub band_index: usize,
    pub drawings: &'a Drawings,
    pub projection: DrawingProjection<'a>,
    pub history_right: f32,
    pub total: usize,
    pub pass: DrawPass,
    pub content_editing: Option<usize>,
    pub hover: Option<ChartPoint>,
}
impl DrawingPass<'_> {
    /// The owner's scenes for this band and pass, each object followed by
    /// its off-band caret on the over pass.
    fn objects(&mut self) {
        let chart_rect = egui_rect(self.band.rect);
        let clipped = self.painter.with_clip_rect(chart_rect);
        let source = SharedSource {
            drawings: self.drawings,
            content_editing: self.content_editing,
        };
        self.projection.band_scenes(
            source,
            (self.band, self.band_index),
            self.pass,
            (self.history_right, self.total),
            (
                &TextFonts(self.painter.ctx()),
                &crate::theme::get(self.painter.ctx()).resolved,
            ),
            &mut |scene, caret| {
                paint_scene(&clipped, scene);
                if let Some((drawing, points)) = caret {
                    let points: SmallVec<[egui::Pos2; 4]> =
                        points.iter().copied().map(pos).collect();
                    bands::paint_off_band_caret(&clipped, chart_rect, &points, drawing);
                }
            },
        );
    }
    fn draft(&mut self) {
        let Some(draft) = self.projection.draft_scene(
            self.drawings,
            self.hover,
            (self.band, self.band_index),
            (self.history_right, self.total),
            (
                &TextFonts(self.painter.ctx()),
                &crate::theme::get(self.painter.ctx()).resolved,
            ),
        ) else {
            return;
        };
        let chart_rect = egui_rect(self.band.rect);
        let clipped = self.painter.with_clip_rect(chart_rect);
        paint_scene(&clipped, &draft.scene);
        // What the next click will do, printed where the eye already is.
        // The rail's `n/N` badge says the same thing on the far side of
        // the screen, which is why a trader who drags a three-anchor tool
        // and lets go reads the waiting object as frozen.
        if let Some(cursor) = draft.cursor {
            paint_placement_hint(
                &clipped,
                chart_rect,
                pos(cursor),
                draft.draft.tool,
                draft.draft.points.len(),
            );
        }
    }
}

impl DrawingPass<'_> {
    pub fn paint(
        &mut self,
        registry: &super::RenderRegistry,
        anchors: &crate::strategy_anchors::StrategyAnchors,
        closed_slots: usize,
    ) {
        let DrawingPass {
            painter,
            band,
            band_index,
            drawings,
            history_right,
            total,
            pass,
            ..
        } = *self;
        registry.drawings(self);
        if pass == DrawPass::UnderCandles {
            return;
        }
        let Some(scale) = band.scale.as_ref() else {
            return;
        };
        let clipped = painter.with_clip_rect(egui_rect(band.rect));
        // Badges paint outside the visibility gate above: a hidden drawing
        // hides its geometry, never the fact that a bot rides it — an
        // invisible armed instance is the one state this surface must not
        // allow. One badge per drawing however many ride it; zero when none.
        for stack in anchors.stacks() {
            let (instance, riders) = (stack.speaker, stack.riders);
            let Some(index) = drawings.index_of(instance.drawing) else {
                continue;
            };
            let drawing = &drawings.items()[index];
            if !bands::drawing_in_band(drawing, band)
                || (drawing.band == DrawingBand::AllBands && band_index != 0)
            {
                continue;
            }
            let points: SmallVec<[egui::Pos2; 4]> = self
                .projection
                .projected_drawing_points(drawing, history_right, total, scale)
                .into_iter()
                .map(pos)
                .collect();
            super::super::strategies::paint_strategy_badge(
                &clipped,
                (instance, riders),
                drawing,
                &points,
                drawings.all_hidden(),
                closed_slots,
            );
        }

        registry.drawing_draft(self);
    }
}
