//! The paint passes of the order-flow view, over the frame the core's
//! projection request answered — the
//! depth map behind the candles, the bubbles over them, the key, the
//! book's status badge and the live strip beside the price axis.
//!
//! Each pass hands its frame, its [`ProjectedLayout`] and the pane's state
//! to [`quantick_chart::flow_scene::pane`], which composes the layers, and
//! blits them; nothing here is retained between frames.

use eframe::egui;
use quantick_chart::flow_geometry::ProjectedLayout;
use quantick_chart::flow_scene::lane::lane_boundary;
use quantick_chart::flow_scene::pane;
use quantick_engine::BarFootprint;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;

use crate::chart::PriceScale;
use crate::live_strip;
use crate::scene_painter::{EguiRect as _, FontMeasure, flow_rect, paint_layers};
use crate::viewport::Viewport;
use quantick_chart::indicator_scene::primitive_count as primitives;
use quantick_orderflow::frame_stages::{FrameStage, StageMarks as _};
use quantick_shell_runtime::metrics::StageClock;

use super::OrderflowView;

impl OrderflowView {
    /// `frame`'s layout over the chart, the strip the pane carved left of the
    /// divider included: every painter and the cursor's lookup map through it.
    pub(crate) fn projected<'a>(
        &self,
        (chart_rect, viewport, total_bars): (egui::Rect, &'a Viewport, usize),
        frame: &VisibleOrderflow,
        lane_px: f32,
    ) -> ProjectedLayout<'a> {
        let (first, slots) = (frame.first_bar_index, frame.slot_count);
        let mut layout = ProjectedLayout::new(
            flow_rect(chart_rect),
            viewport,
            total_bars,
            first,
            slots,
            lane_px,
        );
        (layout.trail_strip_px, layout.prefix_len) = (self.trail_strip_px, self.prefix_len);
        layout
    }

    /// The render style over `background`, in the pane's surface palette.
    fn style(&self, painter: &egui::Painter, background: egui::Color32) -> OrderflowRenderStyle {
        OrderflowRenderStyle::with_appearance(
            self.cached_config(),
            background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        )
    }

    /// The requested tape boundary remains visible while its worker has no frame.
    pub(crate) fn draw_lane_boundary(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        lane_width: f32,
        background: egui::Color32,
    ) {
        let style = self.style(painter, background);
        let boundary = lane_boundary(flow_rect(rect), lane_width, &style);
        paint_layers(painter, boundary.as_slice());
    }

    /// Draw resting liquidity, coverage gaps and factual liquidity changes
    /// behind the candle layer, as [`pane::depth_layers`] composes them.
    /// `inverted` is the candles' own orientation, so the map turns over with
    /// the bars it sits behind.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_background(
        &self,
        painter: &egui::Painter,
        chart_rect: egui::Rect,
        viewport: &Viewport,
        total_bars: usize,
        frame: &VisibleOrderflow,
        canvas_background: egui::Color32,
        lane_width_px: f32,
        inverted: bool,
        bubbles: ((f64, f64), bool),
    ) {
        let layout = self
            .projected((chart_rect, viewport, total_bars), frame, lane_width_px)
            .with_inverted(inverted);
        let mut clock = StageClock::start();
        let style = self.style(painter, canvas_background);
        let placed = self.place_bubbles(&self.bubble_pass(frame, layout, style.clone(), bubbles));
        clock.ended(FrameStage::BubblePlacement, None);
        let held = self.held_heat(frame);
        let pass = &pane::DepthPass {
            frame,
            layout,
            style: &style,
            kept: self.kept_flow(held.as_ref()),
            tape_live: self.tape_end().is_live(),
            pointer: painter.ctx().pointer_hover_pos().map(|at| [at.x, at.y]),
            bbo_lines: quantick_chart::orderflow_layers::bbo_lines_drawn(self.cached_config()),
            price_range: bubbles.0,
            bubbles: placed.as_deref(),
            pixels_per_point: painter.ctx().pixels_per_point(),
        };
        let layers = pane::depth_layers(pass, &mut clock);
        paint_layers(painter, &layers);
        clock.ended(FrameStage::Paint, Some(primitives(&layers)));
        self.record_stages(clock.laps());
    }

    /// Draw factual aggressive prints over the candles, as
    /// [`pane::bubble_layers`] composes them. The canvas's key is not part of
    /// this pass — see [`draw_legend`](Self::draw_legend). `inverted` is the
    /// candles' own orientation; `tick_chart` says the candles are tick bars.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_aggressions(
        &self,
        painter: &egui::Painter,
        chart_rect: egui::Rect,
        viewport: &Viewport,
        total_bars: usize,
        frame: &VisibleOrderflow,
        canvas_background: egui::Color32,
        lane_width_px: f32,
        inverted: bool,
        bubbles: ((f64, f64), bool),
    ) {
        let layout = self.projected((chart_rect, viewport, total_bars), frame, lane_width_px);
        let (layout, style) = (
            layout.with_inverted(inverted),
            self.style(painter, canvas_background),
        );
        let mut clock = StageClock::start();
        let pass = self.bubble_pass(frame, layout, style, bubbles);
        let theme = crate::theme::get(painter.ctx());
        let measure = FontMeasure(painter.ctx(), &theme);
        let fold_glyph = egui_phosphor::regular::PLUS_CIRCLE;
        let layers = pane::bubble_layers(&pass, &self.painted_bubbles(&pass), &measure, fold_glyph);
        clock.ended(FrameStage::Bubbles, Some(primitives(&layers)));
        paint_layers(painter, &layers);
        clock.ended(FrameStage::Paint, Some(primitives(&layers)));
        self.record_stages(clock.laps());
    }

    /// Draw the canvas's compact visual key, as [`pane::flow_key`] composes it.
    ///
    /// Its own pass, not a tail of the bubbles: the legend is chrome about
    /// what the canvas is showing — it names the depth layers too — so hiding
    /// the bubbles must not take it down, and hiding it must not take the
    /// bubbles down. The trader switches it from the canvas's right-click
    /// menu (`ChartLayer::FlowLegend`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_legend(
        &self,
        painter: &egui::Painter,
        chart_rect: egui::Rect,
        frame: &VisibleOrderflow,
        canvas_background: egui::Color32,
        lane_width_px: f32,
        top_inset_px: f32,
        tick_regions: Option<&[quantick_chart::flow_execution::FlowRegionVisual]>,
    ) -> Option<egui::Rect> {
        let pass = pane::KeyPass {
            chart: flow_rect(chart_rect),
            lane_width_px,
            style: self.style(painter, canvas_background),
            grouping_multiple: frame.projection.effective_grouping.multiple,
            top_inset: top_inset_px,
            flow_replaces_history: self.flow_execution_replaces_history(),
            tick_regions,
        };
        let theme = crate::theme::get(painter.ctx());
        let (key, footprint) = pane::flow_key(pass, &FontMeasure(painter.ctx(), &theme))?;
        paint_layers(painter, std::slice::from_ref(&key));
        Some(footprint.egui().intersect(painter.clip_rect()))
    }

    /// Paint the live strip [`live_strip::strip_scene`] lays out. `bar_open_ms`
    /// is the forming bar's open time (`None` hides the histogram); `scale` is
    /// the chart's own price scale, so everything lines up 1:1 with the chart.
    pub fn draw_live_strip(
        &mut self,
        painter: &egui::Painter,
        strip: egui::Rect,
        scale: &PriceScale,
        canvas_background: egui::Color32,
        bar_open_ms: Option<i64>,
        forming: Option<&BarFootprint>,
    ) {
        let palette = crate::theme::get(painter.ctx());
        self.sync_published();
        let rows = self.live_strip_rows(bar_open_ms, forming);
        let published = self.published();
        let book = published.ladder.as_ref().map(|ladder| live_strip::Touch {
            best_bid: ladder.best_bid.map(|level| level.price()),
            best_ask: ladder.best_ask.map(|level| level.price()),
        });
        let bucket_width = published
            .frame
            .as_deref()
            .map_or(published.base_price_grouping, |f| {
                f.projection.effective_grouping.bucket_width
            });
        let layers = live_strip::strip_scene(&live_strip::StripInputs {
            strip: flow_rect(strip),
            scale,
            background: crate::scene_painter::premultiplied(canvas_background),
            colors: self
                .cached_config()
                .palette
                .bubble_rgb(&palette.resolved.orderflow),
            rows: &rows,
            bucket_width,
            book,
        });
        paint_layers(painter, &layers);
    }
}
