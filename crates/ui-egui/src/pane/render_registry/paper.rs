//! Paper rendering borrows the account view, never the layer policy or application.
use super::{Contribution, Package};
use crate::{chart::PriceScale, paper_trading::PaperTrading, scene_painter};
use eframe::egui;
use quantick_session::trade_scene::{TradeAxes, TradeFrame, trade_scene};
pub(super) const PACKAGE: Package = Package {
    layers: &[
        quantick_layers::ChartLayer::PaperTrading,
        quantick_layers::ChartLayer::TradePaint,
    ],
    contributions: &[Contribution::Trades(trades), Contribution::Paper(paper)],
};
pub(in crate::pane) struct PaperPass<'a> {
    pub paper: &'a mut PaperTrading,
    pub painter: &'a egui::Painter,
    pub rect: egui::Rect,
    pub tag_right: f32,
    pub gutter: egui::Rect,
    pub scale: PriceScale,
    pub reserved_chip_y: Option<f32>,
    pub pointer: Option<egui::Pos2>,
    pub takes_input: bool,
    pub hud_here: bool,
    pub hud_anchor: &'a mut Option<(egui::Rect, PriceScale)>,
}
pub(in crate::pane) struct TradesPass<'a> {
    pub painter: &'a egui::Painter,
    pub frame: &'a TradeFrame<'a>,
    pub trades: &'a [quantick_trading::ClosedTrade],
    pub selected: Option<usize>,
    pub slot: &'a dyn Fn(i64) -> Option<usize>,
    pub x: &'a dyn Fn(usize) -> f32,
}
fn paper(p: &mut PaperPass<'_>) {
    let pointer = if p.takes_input {
        p.pointer
            .or_else(|| p.paper.forced_hover_pointer(p.rect, p.tag_right, &p.scale))
    } else {
        None
    };
    p.paper.draw_layer(
        p.painter,
        p.rect,
        p.tag_right,
        p.gutter.left(),
        &p.scale,
        p.reserved_chip_y,
        pointer,
        p.takes_input,
    );
    let frame = quantick_session::paper::MarkFrame {
        chart: crate::drawings::px_rect(p.rect),
        gutter: crate::drawings::px_rect(p.gutter),
        scale: &p.scale,
        pointer: p.painter.ctx().pointer_hover_pos().map(crate::drawings::px),
        dark: crate::theme::get(p.painter.ctx()).resolved.dark,
    };
    let fonts = super::TextFonts(p.painter.ctx());
    super::paint_scene(p.painter, &p.paper.lock_mark_scene(&frame, &fonts));
    if p.hud_here {
        *p.hud_anchor = Some((p.rect, p.scale));
    }
}
fn trades(p: &mut TradesPass<'_>) {
    let axes = TradeAxes {
        slot_at_time: p.slot,
        x_at_slot: p.x,
    };
    let palette = crate::theme::get(p.painter.ctx());
    let measure = scene_painter::FontMeasure(p.painter.ctx(), &palette);
    let layer = trade_scene(p.frame, p.trades, p.selected, &axes, &measure);
    scene_painter::paint_layers(p.painter, &[layer]);
}
