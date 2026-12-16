//! Drawing geometry reads only the drawings owner, viewport and gesture readback.
//!
//! The tools paint headless [`MarkScene`]s; the drawings crate lays out the
//! off-band caret and the placement hint around them, and `ui-model` the
//! strategy badge. This blits each list through the window's scene painter in
//! the band's surface palette. [`TextFonts`] is how a tool sizes a label with the window's fonts.
use super::super::DrawPass;
use super::{Contribution, Package};
use crate::{
    bands::{self, Band},
    drawings::{Drawings, egui_rect},
    scene_painter::{self, FontMeasure},
};
use eframe::egui;
use quantick_appearance::scene::ScenePrim;
use quantick_drawings::gesture::{DrawingProjection, SharedSource};
use quantick_drawings::{ChartPoint, DrawingBand, MarkScene};
use quantick_ui_model::pane_strategies::badge_scene;

pub(in crate::pane) use crate::drawings::text::TextFonts;

/// Paint `scene` through `painter`: the drawings crate lays each
/// [`quantick_drawings::MarkShape`] out as one prim, in the pane's surface
/// palette, and the window's one scene painter blits them.
pub(in crate::pane) fn paint_scene(painter: &egui::Painter, scene: &MarkScene) {
    let palette = crate::theme::get(painter.ctx());
    let prims = scene.prims(&palette.resolved, &TextFonts(painter.ctx()));
    scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
}

/// Lay a list out in the band's surface palette, measured in its fonts, and
/// blit it.
fn paint_built(
    painter: &egui::Painter,
    build: impl FnOnce(&quantick_appearance::ResolvedTheme, &FontMeasure<'_>) -> Vec<ScenePrim>,
) {
    let palette = crate::theme::get(painter.ctx());
    let prims = build(&palette.resolved, &FontMeasure(painter.ctx(), &palette));
    scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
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
        let band_rect = self.band.rect;
        let clipped = self.painter.with_clip_rect(egui_rect(band_rect));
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
                if let Some(caret) = caret.and_then(|(drawing, points)| {
                    quantick_drawings::off_band_caret(band_rect, points, drawing)
                }) {
                    paint_built(&clipped, |_, _| vec![caret]);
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
        let clipped = self.painter.with_clip_rect(egui_rect(self.band.rect));
        paint_scene(&clipped, &draft.scene);
        // What the next click will do, printed where the eye already is.
        // The rail's `n/N` badge says the same thing on the far side of
        // the screen, which is why a trader who drags a three-anchor tool
        // and lets go reads the waiting object as frozen.
        if let Some(cursor) = draft.cursor {
            let (band, tool) = (self.band.rect, draft.draft.tool);
            let placed = draft.draft.points.len();
            paint_built(&clipped, |theme, fonts| {
                quantick_drawings::placement_hint(band, cursor, tool, placed, theme, fonts)
            });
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
            let points: Vec<[f32; 2]> = self
                .projection
                .projected_drawing_points(drawing, history_right, total, scale)
                .into_iter()
                .map(|point| [point.x, point.y])
                .collect();
            paint_built(&clipped, |theme, fonts| {
                let shown = (drawings.all_hidden(), closed_slots);
                badge_scene((instance, riders), drawing, &points, shown, theme, fonts)
            });
        }

        registry.drawing_draft(self);
    }
}
