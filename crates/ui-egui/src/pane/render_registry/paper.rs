//! Paper rendering borrows the account view, never the layer policy or application.
use super::{Contribution, Package};
use crate::{chart::PriceScale, paper_trading::PaperTrading, scene_painter};
use eframe::egui;
use quantick_session::trade_scene::{ShownTrade, TradeAxes, TradeFrame, trade_scene};
pub(super) const PACKAGE: Package = Package {
    layers: &[],
    contributions: &[Contribution::Trades(trades), Contribution::Paper(paper)],
};
pub(in crate::pane) struct PaperPass<'a> {
    pub paper: &'a mut PaperTrading,
    pub painter: &'a egui::Painter,
    pub rect: egui::Rect,
    pub tag_right: f32,
    pub gutter: egui::Rect,
    pub scale: PriceScale,
    pub hand_scale: PriceScale,
    pub tag_scale: PriceScale,
    pub reserved_chip_y: Option<f32>,
    pub pointer: Option<egui::Pos2>,
    pub takes_input: bool,
    pub chip_rows: Option<&'a mut Vec<f32>>,
}
pub(in crate::pane) struct TradesPass<'a> {
    pub painter: &'a egui::Painter,
    pub frame: &'a TradeFrame<'a>,
    pub trades: &'a [ShownTrade<'a>],
    pub selected: Option<usize>,
    pub axes: &'a TradeAxes<'a>,
}
fn paper(p: &mut PaperPass<'_>) {
    let pointer = if p.takes_input {
        p.pointer
            .or_else(|| (p.paper).forced_hover_pointer(p.rect, p.tag_right, &p.hand_scale))
    } else {
        None
    };
    let rows = p.paper.draw_layer(
        p.painter,
        p.rect,
        p.tag_right,
        p.gutter.left(),
        [&p.scale, &p.hand_scale],
        p.reserved_chip_y,
        pointer,
        p.takes_input,
    );
    if let Some(chip_rows) = p.chip_rows.as_deref_mut() {
        chip_rows.extend(rows);
    }
    let palette = crate::theme::get(p.painter.ctx());
    let frame = quantick_session::paper::MarkFrame {
        chart: crate::drawings::px_rect(p.rect),
        gutter: crate::drawings::px_rect(p.gutter),
        scale: &p.scale,
        axis: &p.tag_scale,
        pointer: p.painter.ctx().pointer_hover_pos().map(crate::drawings::px),
        dark: palette.resolved.dark,
    };
    let fonts = super::TextFonts(p.painter.ctx());
    let marks = (p.paper.lock_mark_scene(&frame, &fonts)).prims(&palette.resolved, &fonts);
    scene_painter::paint_inside(p.painter, &marks, &palette);
}
fn trades(p: &mut TradesPass<'_>) {
    let palette = crate::theme::get(p.painter.ctx());
    let measure = scene_painter::FontMeasure(p.painter.ctx(), &palette);
    let layer = trade_scene(p.frame, p.trades, p.selected, p.axes, &measure);
    scene_painter::paint_layers(p.painter, &[layer]);
}
