//! The paint passes of the order-flow view, over the frame the core's
//! projection request answered — the
//! depth map behind the candles, the bubbles over them, the key, the
//! book's status badge and the live strip beside the price axis.
//!
//! Each pass builds one [`ProjectedLayout`] and one [`RenderContext`] on
//! the stack from borrowed inputs and hands them to the renderer; nothing
//! here is retained between frames.

use eframe::egui;
use quantick_chart::flow_scene::bbo_lines::bbo_lines;
use quantick_chart::flow_scene::heatmap::heatmap_background;
use quantick_chart::flow_scene::lane::{lane_boundary, live_lane_marks, past_tape_edge};
use quantick_chart::flow_scene::legend::compact_legend;
use quantick_chart::flow_scene::liquidity_events::liquidity_events;
use quantick_engine::BarFootprint;

use crate::chart::PriceScale;
use crate::live_strip;
use crate::scene_painter::{EguiRect as _, flow_rect};
use crate::viewport::Viewport;
use quantick_chart::flow_geometry::ProjectedLayout;
use quantick_chart::flow_scene::bubbles::aggression_bubbles;
use quantick_chart::flow_scene::context::RenderContext;
use quantick_orderflow::config::theme::OrderflowRenderStyle;

use quantick_orderflow::engine::VisibleOrderflow;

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
        layout.trail_strip_px = self.trail_strip_px;
        layout
    }

    /// The requested tape boundary remains visible while its worker has no frame.
    pub(crate) fn draw_lane_boundary(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        lane_width: f32,
        background: egui::Color32,
    ) {
        let style = OrderflowRenderStyle::with_appearance(
            self.cached_config(),
            background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        let boundary = lane_boundary(flow_rect(rect), lane_width, &style);
        crate::scene_painter::paint_layers(painter, boundary.as_slice());
    }

    /// Draw resting liquidity, coverage gaps and factual liquidity changes
    /// behind the candle layer. `inverted` is the candles' own orientation,
    /// so the map turns over with the bars it sits behind.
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
    ) {
        let layout = self.projected((chart_rect, viewport, total_bars), frame, lane_width_px);
        let layout = layout.with_inverted(inverted);
        let style = OrderflowRenderStyle::with_appearance(
            self.cached_config(),
            canvas_background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        // The frame's book is today's: a held tape draws its own beside it.
        let right = chart_rect.right() - lane_width_px * f32::from(!self.tape_end().is_live());
        let depth = painter.with_clip_rect(chart_rect.with_max_x(right));
        let context = RenderContext::new(&frame.projection, layout, &style)
            .with_current_book_live(frame.current_book_live);
        let pointer = painter.ctx().pointer_hover_pos().map(|at| [at.x, at.y]);
        let lines = super::layers::bbo_lines_drawn(self.cached_config());
        let paint = |painter: &egui::Painter, layer: Option<_>| {
            crate::scene_painter::paint_layers(painter, Option::as_slice(&layer));
        };
        paint(&depth, heatmap_background(context.heat_frame(), pointer));
        if let Some(heat) = self.held_heat(frame) {
            let mut tape = style.clone();
            tape.depth_layer = false;
            let held = RenderContext::new(&heat, layout.with_lane_only(), &tape).heat_frame();
            paint(painter, heatmap_background(held, pointer));
            paint(painter, bbo_lines(held, lines));
        }
        paint(&depth, bbo_lines(context.heat_frame(), lines));
        paint(painter, live_lane_marks(context.heat_frame()));
        paint(&depth, Some(liquidity_events(context.heat_frame())));
    }

    /// Draw factual aggressive prints over the candles. The canvas's key is
    /// not part of this pass — see [`draw_legend`](Self::draw_legend).
    /// `inverted` is the candles' own orientation, as in
    /// [`draw_background`](Self::draw_background); `tick_chart` says the
    /// candles are tick bars, the only ones the candle gain is set on.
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
        price_range: (f64, f64),
        tick_chart: bool,
    ) {
        let layout = self.projected((chart_rect, viewport, total_bars), frame, lane_width_px);
        let layout = layout.with_inverted(inverted);
        let mut style = OrderflowRenderStyle::with_appearance(
            self.cached_config(),
            canvas_background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        // FLOW owns tick-candle executions even when the Tape lane is hidden.
        style.aggression_layer &= !self.flow_execution_replaces_history();
        style.bubbles.display_scale = style.bubbles.display_scale.painted(tick_chart);
        style.dot_sizing = frame
            .volume_dots
            .as_ref()
            .and_then(|scale| self.dot_rungs().sizing(scale, chart_rect.height()));
        // A held tape draws its own frozen past, and nothing until it has one.
        let (tape_dots, tape_rebuilds, past_dots) = self.tape_memories();
        let past = match self.published().past_tape.as_deref() {
            _ if self.tape_end().is_live() || !self.cached_config().native_tape() => None,
            Some(past) => Some(past),
            None => return,
        };
        let projection = past.map_or(&*frame.projection, |past| &*past.projection);
        let context = RenderContext::new(projection, layout, &style)
            .with_tape_price_range(price_range)
            .with_tape_memory(
                tape_dots,
                frame.tape_overlay.as_ref().filter(|_| past.is_none()),
            )
            .with_tape_rebuilds(past.is_none().then_some((
                tape_rebuilds as &dyn quantick_chart::flow_scene::context::TapeProjector,
                &frame.projection,
            )))
            .with_past_tape(past.map(|past| (past_dots, past)));
        let context = match (self.tape_edge(frame), frame.volume_dots.as_ref()) {
            (Some(edge), Some(dots)) => context.with_tape_time(edge, dots.tape_window_ms),
            _ => context,
        };
        let theme = crate::theme::get(painter.ctx());
        let measure = crate::scene_painter::FontMeasure(painter.ctx(), &theme);
        let fold_glyph = egui_phosphor::regular::PLUS_CIRCLE;
        let bubbles = aggression_bubbles(&context, &measure, fold_glyph);
        crate::scene_painter::paint_layers(painter, &bubbles);
        let edge = context.tape_time.map(|(edge, _)| edge);
        let scene = past_tape_edge(context.heat_frame(), edge, past);
        crate::scene_painter::paint_layers(painter, scene.as_slice());
    }

    /// Draw the canvas's compact visual key.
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
        viewport: &Viewport,
        total_bars: usize,
        frame: &VisibleOrderflow,
        canvas_background: egui::Color32,
        lane_width_px: f32,
        top_inset_px: f32,
        tick_regions: Option<&[quantick_chart::flow_execution::FlowRegionVisual]>,
    ) -> Option<egui::Rect> {
        let mut layout = self.projected((chart_rect, viewport, total_bars), frame, lane_width_px);
        let theme = crate::theme::get(painter.ctx());
        let mut style = OrderflowRenderStyle::with_appearance(
            self.cached_config(),
            canvas_background.to_array(),
            &theme.resolved.orderflow,
        );
        style.legend_top_inset = top_inset_px;
        if self.flow_execution_replaces_history() && !style.live_lane.tape_only {
            // FLOW has its own unboxed palette key; retain the historical L2 key.
            // The tape wears no Buy/Sell key: its bubbles' colours say it.
            style.aggression_layer = false;
            style.lane_aggression_layer = false;
        }
        if tick_regions.is_some() && !style.live_lane.tape_only {
            layout.chart_rect =
                flow_rect(chart_rect.with_max_x(chart_rect.right() - lane_width_px));
        }
        let multiple = frame.projection.effective_grouping.multiple;
        let measure = crate::scene_painter::FontMeasure(painter.ctx(), &theme);
        let area = layout.chart_rect;
        let key = compact_legend(&style, area, multiple, tick_regions, &measure)?;
        let clip = painter.with_clip_rect(area.egui());
        crate::scene_painter::paint(&clip, egui::Pos2::ZERO, &key.prims, &theme);
        Some(key.footprint.egui().intersect(clip.clip_rect()))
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
        crate::scene_painter::paint_layers(painter, &layers);
    }
}
