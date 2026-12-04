//! One quiet, opt-in weighted-price dot per candle, or per held group of
//! candles when zoomed out, from the native trade ladders.
use super::{Contribution, FootprintPass, Package};
use crate::pane::constants::CANDLE_AGGRESSION_DOT_OPACITY;
use crate::scene_painter::{egui_mesh, premultiplied};
use eframe::egui;
use quantick_appearance::scene::Mesh;
use quantick_chart::flow_scene::bubble::{SphereShading, add_shaded_sector};
use quantick_layers::ChartLayer;
use quantick_orderflow::config::painting::PIE_START_ANGLE;
use quantick_orderflow::projection::{CandleDotView, PriceWindow, project_candle_dots};
use rust_decimal::prelude::ToPrimitive as _;

pub(super) const PACKAGE: Package = Package {
    layers: &[ChartLayer::CandleAggression],
    contributions: &[Contribution::Footprint(paint)],
};

fn paint(pass: &mut FootprintPass<'_>) {
    let palette = &pass.frame.palette;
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
    let buy = palette.buy().gamma_multiply(CANDLE_AGGRESSION_DOT_OPACITY);
    let sell = palette.sell().gamma_multiply(CANDLE_AGGRESSION_DOT_OPACITY);
    let mut mesh = Mesh::default();
    for dot in projected.marks {
        let Some(price) = dot.price.to_f64() else {
            continue;
        };
        // The group's centre: its first and last candle, halfway.
        let x = ((frame.x_center)(dot.slot) + (frame.x_center)(dot.last_slot)) / 2.0;
        let center = [x, frame.scale.y(price)];
        if dot.buy_quantity.is_zero() || dot.sell_quantity.is_zero() {
            frame.painter.circle_filled(
                egui::pos2(center[0], center[1]),
                dot.radius_px,
                if dot.buy_quantity.is_zero() {
                    sell
                } else {
                    buy
                },
            );
        } else {
            let total = dot.buy_quantity.saturating_add(dot.sell_quantity);
            let share = dot
                .buy_quantity
                .checked_div(total)
                .and_then(|ratio| ratio.to_f32())
                .unwrap_or(0.5);
            let sweep = share * std::f32::consts::TAU;
            add_shaded_sector(
                &mut mesh,
                center,
                dot.radius_px,
                PIE_START_ANGLE,
                sweep,
                SphereShading::flat(premultiplied(buy)),
            );
            add_shaded_sector(
                &mut mesh,
                center,
                dot.radius_px,
                PIE_START_ANGLE + sweep,
                std::f32::consts::TAU - sweep,
                SphereShading::flat(premultiplied(sell)),
            );
        }
    }
    if !mesh.vertices.is_empty() {
        frame
            .painter
            .add(egui::Shape::mesh(egui_mesh(&mesh, egui::Pos2::ZERO)));
    }
}
