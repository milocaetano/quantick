use super::{Contribution, Package};
use crate::{chart::PriceScale, orderflow_view::OrderflowView, viewport::Viewport};
use eframe::egui;
use quantick_orderflow::engine::VisibleOrderflow;
pub(super) const PACKAGE: Package = Package {
    layers: &[
        quantick_layers::ChartLayer::TapeChart,
        quantick_layers::ChartLayer::TapeHeatmap,
        quantick_layers::ChartLayer::TapeBubbles,
        quantick_layers::ChartLayer::Heatmap,
        quantick_layers::ChartLayer::Bubbles,
        quantick_layers::ChartLayer::LiveStrip,
        quantick_layers::ChartLayer::LaneMarks,
        quantick_layers::ChartLayer::DepthGaps,
        quantick_layers::ChartLayer::BubbleOverlapMerge,
        quantick_layers::ChartLayer::TapeOnly,
        quantick_layers::ChartLayer::NativeTape,
        quantick_layers::ChartLayer::TapeBboLines,
    ],
    contributions: &[
        Contribution::Heatmap(background),
        Contribution::Aggressions(aggressions),
        Contribution::Strip(strip),
    ],
};
pub(in crate::pane) struct FlowPass<'a> {
    pub owner: &'a OrderflowView,
    pub painter: &'a egui::Painter,
    pub rect: egui::Rect,
    pub viewport: &'a Viewport,
    pub total: usize,
    pub projection: &'a VisibleOrderflow,
    pub background: egui::Color32,
    pub lane_width: f32,
    pub inverted: bool,
    pub price_range: (f64, f64),
    /// The candles are tick bars: the candle gain paints only there.
    pub tick_chart: bool,
}
pub(in crate::pane) struct StripPass<'a> {
    pub owner: &'a mut OrderflowView,
    pub painter: &'a egui::Painter,
    pub places: &'a [quantick_chart::side_columns::ColumnPlace],
    pub scale: &'a PriceScale,
    pub background: egui::Color32,
    pub partial_time: Option<i64>,
    pub forming: Option<&'a quantick_engine::BarFootprint>,
}
fn background(p: &mut FlowPass<'_>) {
    p.owner.draw_background(
        p.painter,
        p.rect,
        p.viewport,
        p.total,
        p.projection,
        p.background,
        p.lane_width,
        p.inverted,
        (p.price_range, p.tick_chart),
    );
}
fn aggressions(p: &mut FlowPass<'_>) {
    p.owner.draw_aggressions(
        p.painter,
        p.rect,
        p.viewport,
        p.total,
        p.projection,
        p.background,
        p.lane_width,
        p.inverted,
        (p.price_range, p.tick_chart),
    );
}
fn strip(p: &mut StripPass<'_>) {
    p.owner.draw_columns(
        p.painter,
        p.places,
        p.scale,
        p.background,
        (p.partial_time, p.forming),
    );
}
