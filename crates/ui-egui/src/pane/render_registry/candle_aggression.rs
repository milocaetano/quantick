//! One quiet, opt-in weighted-price dot per candle, or per held group of
//! candles when zoomed out, from the native trade ladders.
use super::{Contribution, FootprintPass, Package};
use eframe::egui;
use quantick_chart::candle_scene::candle_aggression_prims;
use quantick_layers::ChartLayer;
use quantick_orderflow::projection::{CandleDotView, PriceWindow, project_candle_dots};
use quantick_ui_model::pane::CANDLE_AGGRESSION_DOT_OPACITY;

pub(super) const PACKAGE: Package = Package {
    layers: &[ChartLayer::CandleAggression],
    contributions: &[Contribution::Footprint(paint)],
};

fn paint(pass: &mut FootprintPass<'_>) {
    let palette = pass.palette;
    if !pass.candle_aggression {
        return;
    }
    let frame = pass.frame;
    let Some(prices) = PriceWindow::from_f64_range(frame.scale.range()) else {
        return;
    };
    let view = CandleDotView {
        prices,
        candle_width_px: frame.candle_width,
        visible: frame.visible,
        candles_per_mark: pass.lod.candle_groups.choose(frame.candle_width),
    };
    let partial = pass
        .current_partial
        .map(|ladder| (frame.partial_slot, ladder));
    let inputs = view.trade_built(frame.footprints, frame.first_state_slot, partial);
    let projected = project_candle_dots(inputs, pass.native_grid, view);
    let prims = candle_aggression_prims(
        &projected.marks,
        frame.scale,
        frame.x_center,
        &palette.resolved,
        CANDLE_AGGRESSION_DOT_OPACITY,
    );
    crate::scene_painter::paint(pass.painter, egui::Pos2::ZERO, &prims, palette);
}
