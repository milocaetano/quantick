//! Provenance markers share the chart's viewport and current trade-derived bars.
//! `quantick_chart::divider_scene` decides them; this blits them in the pane's
//! surface palette, which also resolves their colours.
use super::{Contribution, Package};
use crate::{scene_painter, theme, viewport::Viewport};
use eframe::egui;
use quantick_appearance::{ResolvedTheme, scene::ScenePrim};
use quantick_chart::divider_scene::{self as scene, DividerFrame};
pub(super) const PACKAGE: Package = Package {
    layers: &[
        quantick_layers::ChartLayer::BackfillDivider,
        quantick_layers::ChartLayer::SeamDivider,
    ],
    contributions: &[
        Contribution::Seam(seam),
        Contribution::Backfill(backfill),
        Contribution::FeedGaps(feed_gaps),
    ],
};
pub(in crate::pane) struct DividerPass<'a> {
    pub painter: &'a egui::Painter,
    pub pane: egui::Rect,
    pub total: usize,
    pub candle_width: f32,
    pub viewport: &'a Viewport,
    pub seam: usize,
    pub boundary: Option<usize>,
    pub bars: &'a [quantick_engine::Bar],
    pub gaps: &'a [quantick_sources::feed_event::FeedGap],
}
impl DividerPass<'_> {
    fn paint(&self, build: impl FnOnce(&DividerFrame<'_>, &ResolvedTheme) -> Vec<ScenePrim>) {
        let palette = theme::get(self.painter.ctx());
        let frame = DividerFrame {
            pane: scene_painter::flow_rect(self.pane),
            total: self.total,
            candle_width: self.candle_width,
            viewport: self.viewport,
            seam: self.seam,
        };
        let prims = build(&frame, &palette.resolved);
        scene_painter::paint(self.painter, egui::Pos2::ZERO, &prims, &palette);
    }
}
fn seam(p: &mut DividerPass<'_>) {
    p.paint(scene::seam);
}
fn backfill(p: &mut DividerPass<'_>) {
    p.paint(|frame, theme| scene::backfill(frame, p.boundary, theme));
}
fn feed_gaps(p: &mut DividerPass<'_>) {
    let gaps = p.gaps.iter().map(|gap| (gap.to_ms, gap.duration_label()));
    p.paint(|frame, theme| scene::feed_gaps(frame, p.bars, gaps, theme));
}
