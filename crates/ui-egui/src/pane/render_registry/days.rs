//! Where the display day turns over: a near-invisible full-height rule under
//! the candles. The time strip names the new day itself, as TradingView does
//! — the day number alone where it turns (`quantick_chart::time_marks`).
//!
//! Where the turns fall is `quantick_chart::day_turn`'s; this module paints
//! the rule.
use super::{Contribution, Package};
use crate::{scene_painter, theme, viewport::Viewport};
use eframe::egui;
use quantick_chart::day_turn::DayTurn;
use quantick_chart::pane_scene::day_rule_prims;
pub(super) const PACKAGE: Package = Package {
    layers: &[quantick_layers::ChartLayer::DaySeparator],
    contributions: &[Contribution::DayRule(day_rule)],
};
/// The rule across the candles, painted under them with the grid.
pub(in crate::pane) struct DayRulePass<'a> {
    /// Clipped to the candles' extent: the rule spans its height.
    pub painter: &'a egui::Painter,
    pub history: egui::Rect,
    pub total: usize,
    pub candle_width: f32,
    pub viewport: &'a Viewport,
    pub turns: &'a [DayTurn],
}
fn day_rule(p: &mut DayRulePass<'_>) {
    let palette = theme::get(p.painter.ctx());
    let prims = day_rule_prims(
        p.turns,
        p.viewport,
        scene_painter::flow_rect(p.history),
        p.total,
        p.candle_width,
    );
    scene_painter::paint(p.painter, egui::Pos2::ZERO, &prims, &palette);
}
