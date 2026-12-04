//! The per-frame path of the order-flow view: the projection request the
//! pane sends every frame, and the passes that paint the answer — the
//! depth map behind the candles, the bubbles over them, the key, the
//! book's status badge and the live strip beside the price axis.
//!
//! Each pass builds one [`ProjectedLayout`] and one [`RenderContext`] on
//! the stack from borrowed inputs and hands them to the renderer; nothing
//! here is retained between frames.

use quantick_orderflow::engine::PENDING_LANE_REFERENCE_MS;
use std::sync::Arc;

use eframe::egui;
use quantick_chart::flow_scene::bbo_lines::bbo_lines;
use quantick_chart::flow_scene::heatmap::heatmap_background;
use quantick_chart::flow_scene::lane::{lane_boundary, live_lane_marks, past_tape_edge};
use quantick_chart::flow_scene::legend::compact_legend;
use quantick_chart::flow_scene::liquidity_events::liquidity_events;
use quantick_control_handlers::wire::tape_view::TapeViewSnapshot;
use quantick_engine::BarFootprint;
use quantick_orderbook::BookLevel;
use quantick_orderflow::engine::{ProjectionRequest, VisibleOrderflow};
use quantick_orderflow::projection::{PaneGeometry, normalized_area_size};
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{HeatmapProjection, LiveEdge};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::chart::PriceScale;
use crate::live_strip;
use crate::scene_painter::{EguiRect as _, flow_rect};
use quantick_chart::flow_geometry::ProjectedLayout;
use quantick_chart::flow_scene::context::RenderContext;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use crate::orderflow_worker::BookCommand;
use crate::viewport::Viewport;
use quantick_chart::flow_scene::bubbles::aggression_bubbles;

use super::{OrderflowView, VisibleBarTimeline};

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
            &self.config,
            background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        let boundary = lane_boundary(flow_rect(rect), lane_width, &style);
        crate::scene_painter::paint_layers(painter, boundary.as_slice());
    }

    /// Request projection of the visible bar slice and return the newest
    /// already-built frame. Never blocks: a heavy projection only delays the
    /// next frame swap, not the UI.
    pub fn project_visible(
        &mut self,
        timeline: VisibleBarTimeline<'_>,
        lane: bool,
        on_newest_bar: bool,
        lane_reference_ms: Option<i64>,
        price_range: (f64, f64),
        pane_geometry: Option<PaneGeometry>,
    ) -> Option<Arc<VisibleOrderflow>> {
        if !self.config.any_layer_enabled() {
            return None;
        }
        self.sync_published();
        // Zoom, retention and the live edge all move under a held end.
        self.set_tape_end(self.tape_end);
        let request = ProjectionRequest {
            timeline_revision: timeline.revision,
            first_bar_index: timeline.first_bar_index,
            closed: timeline.closed.to_vec(),
            partial: timeline.partial.cloned(),
            lane,
            on_newest_bar,
            lane_reference_ms,
            lane_now_ms: self.lane_now_ms(),
            lane_end_cap_ms: self.pane_tape.window_cap_ms(),
            price_range,
            // The tape's level follows its own prints, never the candle axis.
            dot_zoom: pane_geometry.map(|geometry| {
                let tape_span = self.tape_price_range().map(|(low, high)| high - low);
                self.dot_rungs
                    .choose(geometry, &self.config, price_range, tape_span)
            }),
        };
        // Every frame, with no gate of its own. The worker coalesces requests
        // latest-wins and decides for itself what is worth rebuilding, so the
        // only thing a gate here could add is a bar snapshot older than the
        // prints it is supposed to place — which is how a fresh print ends up
        // outside the timeline and drawn nowhere.
        let frame = self.complete_pending_frame(&request);
        self.worker.send(BookCommand::Project(request));
        frame
    }

    /// The published frame, with the prints the worker has not published
    /// yet overlaid ([`quantick_orderflow::pane_tape::PaneTape::complete_frame`]).
    pub(super) fn complete_pending_frame(
        &mut self,
        request: &ProjectionRequest,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.pane_tape
            .complete_frame(&self.config, request, self.published.frame.as_ref())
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
            &self.config,
            canvas_background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        // The frame's book is today's: a held tape draws its own beside it.
        let right = chart_rect.right() - lane_width_px * f32::from(!self.tape_end.is_live());
        let depth = painter.with_clip_rect(chart_rect.with_max_x(right));
        let context = RenderContext::new(&frame.projection, layout, &style)
            .with_current_book_live(frame.current_book_live);
        let pointer = painter.ctx().pointer_hover_pos().map(|at| [at.x, at.y]);
        let lines = super::layers::bbo_lines_drawn(&self.config);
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
            &self.config,
            canvas_background.to_array(),
            &crate::theme::get(painter.ctx()).resolved.orderflow,
        );
        // FLOW owns tick-candle executions even when the Tape lane is hidden.
        style.aggression_layer &= !self.flow_execution_replaces_history();
        style.bubbles.display_scale = style.bubbles.display_scale.painted(tick_chart);
        style.dot_sizing = frame
            .volume_dots
            .as_ref()
            .and_then(|scale| self.dot_rungs.sizing(scale, chart_rect.height()));
        // A held tape draws its own frozen past, and nothing until it has one.
        let past = match self.published.past_tape.as_deref() {
            _ if self.tape_end.is_live() || !self.config.native_tape() => None,
            Some(past) => Some(past),
            None => return,
        };
        let projection = past.map_or(&*frame.projection, |past| &*past.projection);
        let context = RenderContext::new(projection, layout, &style)
            .with_tape_price_range(price_range)
            .with_tape_memory(
                &self.tape_dots,
                frame.tape_overlay.as_ref().filter(|_| past.is_none()),
            )
            .with_tape_rebuilds(past.is_none().then_some((
                &self.tape_rebuilds as &dyn quantick_chart::flow_scene::context::TapeProjector,
                &frame.projection,
            )))
            .with_past_tape(past.map(|past| (&self.past_dots, past)));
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

    /// The book beside a tape held in the past, on the tape's clock.
    pub(crate) fn held_heat(&self, frame: &VisibleOrderflow) -> Option<Arc<HeatmapProjection>> {
        let edge = self.tape_edge(frame).filter(|_| !self.tape_end.is_live())?;
        let past = self.published.past_tape.as_ref().map(|past| &past.heat);
        let clock = (edge.now_ms, edge.window_ms, frame.slot_count);
        let grouping = frame.projection.effective_grouping;
        Some(self.past_heat.borrow_mut().place(past, clock, grouping))
    }

    /// The native tape's clock: its prints and its past book are placed on it.
    fn tape_edge(&self, frame: &VisibleOrderflow) -> Option<LiveEdge> {
        let edge = frame.live_edge.filter(|_| self.config.native_tape())?;
        let window_ms = self.config.lane_window_ms(edge.reference_ms);
        Some(self.tape_end.edge(edge, self.lane_now_ms(), window_ms))
    }

    /// Where the tape's right edge is held.
    #[must_use]
    pub fn tape_end(&self) -> TapeEnd {
        self.tape_end
    }

    /// Hold the tape at `end`, clamped to now and the retained tape; the
    /// engine hears only a move.
    pub fn set_tape_end(&mut self, end: TapeEnd) {
        let live = self
            .cached_live_end_ms()
            .filter(|_| self.config.native_tape());
        let (window, retained) = self.tape_bounds();
        let end = live.map_or(TapeEnd::Live, |live| end.reclamped(live, window, retained));
        if self.config.stable_tape_groups() {
            if self.tape_end.is_live() && !end.is_live() {
                let memory = self
                    .tape_rebuilds
                    .get_mut()
                    .take_displayed(self.tape_dots.get_mut());
                self.past_dots.get_mut().hold_live(memory);
            } else if !self.tape_end.is_live()
                && end.is_live()
                && let Some(memory) = self.past_dots.get_mut().resume_live()
            {
                self.tape_rebuilds.get_mut().discard();
                *self.tape_dots.get_mut() = memory;
            }
        }
        if std::mem::replace(&mut self.tape_end, end) != end {
            self.worker.send(BookCommand::TapeEnd(end.past_ms()));
        }
    }

    /// A horizontal drag of `delta_px` over a tape `span_px` wide.
    pub fn pan_tape(&mut self, delta_px: f32, span_px: f32) {
        let ((window, retained), live) = (self.tape_bounds(), self.cached_live_end_ms());
        let end = self.tape_end.panned(
            delta_px,
            span_px,
            live.unwrap_or_default(),
            window,
            retained,
        );
        self.set_tape_end(end);
    }

    /// First instant the retained tape is complete from, as last published.
    #[must_use]
    pub fn tape_retained_from_ms(&self) -> Option<i64> {
        self.published.tape_retained_from_ms
    }

    /// The tape's window, resolved against its last frame's reference, and
    /// where its retained tape begins.
    fn tape_bounds(&self) -> (i64, Option<i64>) {
        let edge = self
            .published
            .frame
            .as_ref()
            .and_then(|frame| frame.live_edge);
        let reference = edge.map_or(PENDING_LANE_REFERENCE_MS, |edge| edge.reference_ms);
        (
            self.config.lane_window_ms(reference),
            self.tape_retained_from_ms(),
        )
    }

    /// The tape's time frame for a control readback; `None` without one.
    pub(crate) fn tape_view_snapshot(&self) -> Option<TapeViewSnapshot> {
        let ((window_ms, retained), window) = (self.tape_bounds(), self.config.live_lane.window);
        let snapshot = TapeViewSnapshot::new(self.tape_end(), window, window_ms, retained);
        self.config.native_tape().then_some(snapshot)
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
            &self.config,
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

    /// The live strip's rows: see [`live_strip::forming_rows`].
    pub(crate) fn live_strip_rows(
        &self,
        bar_open_ms: Option<i64>,
        forming: Option<&BarFootprint>,
    ) -> Vec<live_strip::HistogramRow> {
        let frame = self.published.frame.as_deref().map(|f| &*f.projection);
        let footprint = forming.filter(|_| self.config.native_tape());
        let grouping = self.published.base_price_grouping;
        live_strip::forming_rows(frame, grouping, bar_open_ms, footprint)
    }

    /// Draw the live strip: the forming bar's aggression histogram, buys
    /// growing rightward from the centre and sells leftward, on the bubbles'
    /// square-root area rule normalized by the bar itself — it resets on bar
    /// close because the new bar has no clusters yet. The published ladder
    /// contributes only the best bid/ask touch lines (the real spread); the
    /// depth silhouette was retired after live use — it repeated the
    /// heatmap's right edge and buried the histogram. `bar_open_ms` is the
    /// forming bar's open time (`None` hides the histogram); `scale` is the
    /// chart's own price scale, so everything lines up 1:1 with the chart.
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
        painter.rect_filled(strip, egui::Rounding::ZERO, canvas_background);
        painter.line_segment(
            [strip.left_top(), strip.left_bottom()],
            egui::Stroke::new(
                1.0_f32,
                palette
                    .text_muted()
                    .gamma_multiply(live_strip::STRIP_BORDER_ALPHA),
            ),
        );

        let ladder = self.published.ladder.clone();
        let frame = self.published.frame.clone();
        let colors = self.config.palette.bubble_rgb(&palette.resolved.orderflow);
        let clip = painter.with_clip_rect(strip);
        let rows_left = strip.left() + live_strip::STRIP_ROW_INSET_PX;

        // The forming bar's mirrored aggression histogram, from the same
        // projection clusters the bubbles draw — one engine, one aggregation
        // path. Empty whenever those layers publish nothing.
        let histogram = self.live_strip_rows(bar_open_ms, forming);
        if !histogram.is_empty() {
            let bucket_width = frame
                .as_deref()
                .map(|frame| frame.projection.effective_grouping.bucket_width)
                .unwrap_or(self.published.base_price_grouping);
            let reference = live_strip::histogram_reference(&histogram);
            let centre_x = f32::midpoint(rows_left, strip.right());
            let half_width =
                (strip.right() - rows_left) / 2.0 * live_strip::HISTOGRAM_MAX_HALF_FRAC;
            let buy_fill = egui::Color32::from_rgb(colors.buy[0], colors.buy[1], colors.buy[2])
                .gamma_multiply(live_strip::HISTOGRAM_ALPHA);
            let sell_fill = egui::Color32::from_rgb(colors.sell[0], colors.sell[1], colors.sell[2])
                .gamma_multiply(live_strip::HISTOGRAM_ALPHA);
            for row in &histogram {
                // A plain row is one bucket tall; a regional mark declares the
                // whole region it covers. Zero-span marks (older projections)
                // fall back to the bucket width.
                let row_span = if row.price_span > Decimal::ZERO {
                    row.price_span
                } else {
                    bucket_width
                };
                // Ordered on screen, not by price: on an inverted scale the
                // row's higher edge is the lower pixel.
                let a = scale.y((row.price_bucket + row_span).to_f64().unwrap_or(f64::NAN));
                let b = scale.y(row.price_bucket.to_f64().unwrap_or(f64::NAN));
                if !a.is_finite() || !b.is_finite() {
                    continue;
                }
                let (top, bottom) = (a.min(b), a.max(b));
                let buy_extent = normalized_area_size(row.buy, reference) * half_width;
                if buy_extent > 0.0 {
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(centre_x, top),
                        egui::pos2(centre_x + buy_extent, bottom),
                    )
                    .intersect(strip);
                    if rect.is_positive() {
                        clip.rect_filled(rect, egui::Rounding::ZERO, buy_fill);
                    }
                }
                let sell_extent = normalized_area_size(row.sell, reference) * half_width;
                if sell_extent > 0.0 {
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(centre_x - sell_extent, top),
                        egui::pos2(centre_x, bottom),
                    )
                    .intersect(strip);
                    if rect.is_positive() {
                        clip.rect_filled(rect, egui::Rounding::ZERO, sell_fill);
                    }
                }
            }
        }

        // Touch markers last, readable over both layers.
        if let Some(ladder) = &ladder {
            let mark = |price: Option<Decimal>, rgb: [u8; 3]| {
                let Some(price) = price.and_then(|price| price.to_f64()) else {
                    return;
                };
                let y = scale.y(price);
                if !y.is_finite() {
                    return;
                }
                clip.line_segment(
                    [egui::pos2(rows_left, y), egui::pos2(strip.right(), y)],
                    egui::Stroke::new(
                        live_strip::TOUCH_MARKER_STROKE_PX,
                        egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                    ),
                );
            };
            mark(ladder.best_ask.map(BookLevel::price), colors.sell);
            mark(ladder.best_bid.map(BookLevel::price), colors.buy);
        }

        // Honest empty state: the strip is on, no data source has anything —
        // no book (capture off or no snapshot) and no forming-bar aggression.
        if ladder.is_none() && histogram.is_empty() {
            painter.text(
                egui::pos2(strip.center().x, strip.top() + 10.0),
                egui::Align2::CENTER_CENTER,
                "no book",
                palette.label_font(10.0),
                palette.text_muted(),
            );
        }
    }
}
