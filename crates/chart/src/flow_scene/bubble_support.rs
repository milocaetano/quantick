//! Fixtures the bubble scene tests share: marks, styles, frames and the
//! flattened prims a pass emits.

use super::bubble::BubbleColors;
use super::bubbles::aggression_bubbles;
use super::context::RenderContext;
use super::pane::KeptFlow;
use crate::flow_geometry::FlowRect;
use quantick_appearance::FontRole;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::{ScenePrim, TextMeasure};
use quantick_engine::Side;
use quantick_orderbook::BookSide;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette};
use quantick_orderflow::kept_screen::KeptScreen;
use quantick_orderflow::{
    AggressionPrimitive, BubbleStyle, DotSizing, HeatmapConfig, HeatmapProjection, HeatmapTheme,
};
use rust_decimal::Decimal;

/// A pane that keeps `screen` and nothing else beside its frame.
pub(super) fn kept_only(screen: &KeptScreen) -> KeptFlow<'_> {
    KeptFlow {
        held: None,
        screen,
        depth_only_zoom: None,
        bbo_fade: None,
    }
}

/// Text too wide for any bubble, so a pass draws no label.
struct NoRoom;

impl TextMeasure for NoRoom {
    fn measure(&self, _: &str, _: FontRole, _: f32) -> [f32; 2] {
        [f32::MAX, f32::MAX]
    }
}

/// One prim of a pass and the clip its layer paints under.
pub(super) type Shape = (FlowRect, ScenePrim);

/// Every prim the bubble pass emits for `context`, in paint order.
pub(super) fn shapes(context: &RenderContext<'_>) -> Vec<Shape> {
    aggression_bubbles(context, &NoRoom, "+")
        .into_iter()
        .flat_map(|layer| {
            let clip = layer.clip.expect("a bubble layer is clipped");
            layer.prims.into_iter().map(move |prim| (clip, prim))
        })
        .collect()
}

/// The filled discs of `shapes`: centre and radius.
pub(super) fn circles(shapes: &[Shape]) -> Vec<([f32; 2], f32)> {
    shapes
        .iter()
        .filter_map(|(_, prim)| match prim {
            ScenePrim::Circle(center, radius, _) => Some((*center, *radius)),
            _ => None,
        })
        .collect()
}

/// Every filled disc radius `context`'s pass emits, ascending.
pub(super) fn radii(context: &RenderContext<'_>) -> Vec<f32> {
    let mut radii: Vec<f32> = circles(&shapes(context)).iter().map(|c| c.1).collect();
    radii.sort_by(f32::total_cmp);
    radii
}

/// A box of `size` with its top-left corner at `at`.
pub(super) fn rect_at([x, y]: [f32; 2], [width, height]: [f32; 2]) -> FlowRect {
    FlowRect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

/// A box of `size` at the origin.
pub(super) fn rect(width: f32, height: f32) -> FlowRect {
    rect_at([0.0, 0.0], [width, height])
}

/// A volume dot on `live`'s pane holding `quantity` contracts, at `(x, y)`.
pub(super) fn mark(agg_id: u64, live: bool, quantity: i64, x: f64, y: f64) -> AggressionPrimitive {
    AggressionPrimitive {
        agg_id,
        agg_ids: vec![agg_id],
        generation: None,
        side: Side::Buy,
        consumed_side: BookSide::Ask,
        quantity: Decimal::from(quantity),
        buy_share: 1.0,
        live,
        price_bucket: Decimal::ONE,
        price_span: Decimal::ONE,
        price: Decimal::ONE,
        trade_count: 1,
        first_timestamp_ms: 0,
        last_timestamp_ms: 0,
        timestamp_quantity: Decimal::ZERO,
        matched_quantity: Decimal::ZERO,
        buy_quantity: Decimal::from(quantity),
        matched_fraction: 0.0,
        liquidity_event_ids: Vec::new(),
        x,
        y,
        size: 1.0,
        folded_marks: 0,
    }
}

/// A native-grouped frame holding no marks and no volume dots.
pub(super) fn empty_projection() -> HeatmapProjection {
    HeatmapProjection::empty(
        true,
        quantick_orderflow::EffectiveGrouping::resolve(
            quantick_orderflow::DisplayGrouping::Native,
            Decimal::ONE,
            Decimal::from(100),
        ),
    )
}

/// A frame of volume dots holding `marks`.
pub(super) fn projection(marks: Vec<AggressionPrimitive>) -> HeatmapProjection {
    let mut projection = empty_projection();
    projection.volume_dots = true;
    projection.aggressions = marks;
    projection
}

/// The cheap-dot look: one circle per print, no halo, trail or label.
pub(super) fn cheap_dots(min_radius: f32, max_radius: f32) -> BubbleStyle {
    BubbleStyle {
        min_radius,
        max_radius,
        detail_min_radius: 100.0,
        hollow_small_buys: false,
        halo_strength: 0.0,
        trail_length: 0.0,
        show_quantity_labels: false,
        show_trade_count: false,
        ..BubbleStyle::default()
    }
}

/// The style for `config`, drawing cheap dots only (one circle each) on a
/// fixed cell so the radii are comparable across panes.
pub(super) fn style_for(config: &HeatmapConfig) -> OrderflowRenderStyle {
    let mut style = OrderflowRenderStyle::from_config(config, [0, 0, 0, 255]);
    style.bubbles = cheap_dots(2.0, 10.0);
    style.dot_sizing = Some(sizing(config.native_tape(), None));
    style
}

/// A fixed 100 px cell, with `typed_full` its full-size quantity.
pub(super) fn sizing(native_tape: bool, typed_full: Option<Decimal>) -> DotSizing {
    DotSizing {
        native_tape,
        tape_column_px: 100.0,
        candle_column_px: 100.0,
        px_per_price: 100.0,
        typed_full,
    }
}

/// The Bookmap palette's bubble colours under `bubbles`.
pub(super) fn bookmap_colors(bubbles: &BubbleStyle) -> BubbleColors {
    let palette = Palette::for_theme(HeatmapTheme::Bookmap, PremultipliedRgba::from_premultiplied);
    super::bubble::bubble_colors(&palette, bubbles)
}

/// A volume-dots config with the tape-only lane on or off.
pub(super) fn tape_config(tape_only: bool) -> HeatmapConfig {
    let mut config = HeatmapConfig::default();
    config.volume_dots.enabled = true;
    config.live_lane.tape_only = tape_only;
    config
}

/// A native tape on the lane, its book time-averaged when `depth_time_averaging`.
pub(super) fn native_config(depth_time_averaging: bool) -> HeatmapConfig {
    let mut config = tape_config(false);
    config.live_lane.native_tape = true;
    config.live_lane.depth_time_averaging = depth_time_averaging;
    config.show_aggressions = true;
    config.live_lane.enabled = true;
    config.live_lane.show_aggressions = true;
    config
}
