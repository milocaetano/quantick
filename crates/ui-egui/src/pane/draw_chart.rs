//! The paint frame: [`ChartPane::draw_chart`], the order the layers go down
//! in, and the stages it runs them through.
//!
//! [`ChartPane::begin_frame`] resets and snapshots; [`ChartPane::lay_out`] splits
//! and clamps. [`FrameLayout::resolve`] lends the series to each [`DrawFrame`] painter.
//!
//! Under that borrow a step that writes a field cannot be a `&mut self`
//! method, so each writing stage is an owner type in `frame_stages.rs` —
//! [`FlowFrame`] for the tape's layers, [`HistoryStage`] for the candle
//! pane's — handed only the field it writes; a stage whose only write is a
//! published value (the legend's bounds, the paper HUD's anchor, the lane's
//! reference) is a `&self` method here returning it, and the orchestrator
//! stores it. Every step that only reads is a `&self` painter here.
//!
//! The painters below the orchestrator read the frame and write nothing
//! back: the axis claims, the trade marks, the axis marks and dividers, and
//! the canvas chrome. Each takes the [`DrawFrame`] by reference and the
//! values it needs beside it, so the paint order and the per-frame work are
//! the orchestrator's. A painter that has to write a field stays in the
//! orchestrator, because the slices of the series are borrowed across the
//! frame and a `&mut self` method cannot run under them.

use crate::toolrail::ToolRailExt as _;
use eframe::egui;

#[cfg(test)]
#[path = "draw_chart/tests/lane_boundary.rs"]
mod lane_boundary_tests;

use crate::bands::{Band, Bands};
use crate::chart::PriceScale;
use crate::drawings::pos;
use crate::orderflow_view::{LiveLane, OrderflowView};
use crate::plot_area::{PlotAreas, split_time_strip};
use crate::scene_painter::{EguiRect, FontMeasure, flow_rect, pixel_rect};
use crate::theme;
use crate::toolrail::Tool;
use quantick_chart::axis_scene::{LastPrice, PriceAxis, past_lag_warning, strip_numbers};
use quantick_chart::covered_prices::CoveredPrices;
use quantick_chart::pane_split::{self, PaneSplit};
use quantick_chart::pointer_compass;
use quantick_chart::price_tag::{RowChip, TimeChip, grab_left};
use quantick_layers::ChartLayer;
use quantick_orderflow::frame_stages::{FrameStage, StageMarks as _};
use quantick_orderflow::projection::TapeHorizontalGeometry;
use quantick_orderflow::{LaneSide, LaneView, reserved_span_ms};
use quantick_session::pane_stack::TabPane as _;
use quantick_session::{paper::order_tag_band, trade_scene};
use quantick_stores::config::FeedCapabilities;
use quantick_stores::footprint_presentation::CandleDress;

use super::draw_frame::{AxisChips, DrawFrame};
use super::frame_layout::{FrameLayout, FrameStart, nothing_in_view};
use super::frame_stages::{FlowFrame, HistoryStage, refresh_drawing_folds};
use super::primary_button::on_scaled_plot;
use super::render_registry::*;
use super::{
    ChartPane, DrawPass, PaneChrome, PointerCompass, PriceAxisClaims, PriceAxisLevel,
    background_color, draw_live_chip, grid_color,
};

impl ChartPane {
    pub fn draw_chart(
        &mut self,
        painter: &egui::Painter,
        area: egui::Rect,
        chrome: &mut PaneChrome<'_>,
    ) {
        let flow = |_| theme::scope(painter.ctx(), theme::surface(painter.ctx(), self.surface()));
        let _surface = self.core.orderflow.as_ref().map(flow);
        let renderers = self.layer_renderers;
        // A return to live asks this frame, laid out or not, and never a later one.
        let centre = self.core.model.take_live_centre();
        let mut start = self.begin_frame(painter, area, chrome);
        let flow_execution = self
            .orderflow
            .as_ref()
            .is_some_and(|view| view.flow_execution_active())
            && self.core.series.state.tick_membership().is_some();
        if flow_execution {
            start.candle_aggression = false;
        }
        let surface = theme::get(painter.ctx());
        self.frame.axis_metrics = surface.resolved.axis_metrics();
        self.core.indicators.paint_on(&surface.resolved);
        self.core
            .indicators
            .label_volume(chrome.capabilities.traded_volume);
        let layout = self.lay_out(area, chrome.capabilities);
        let axes = theme::axes(painter.ctx());
        let gutter_and_strip = self
            .frame
            .price_gutter
            .zip(self.frame.time_strip)
            .map(|(gutter, strip)| (flow_rect(gutter.egui()), flow_rect(strip.egui())));
        let background_prims = quantick_chart::pane_scene::canvas_background_prims(
            flow_rect(area),
            gutter_and_strip,
            crate::scene_painter::premultiplied(start.canvas_background),
            self.core.orderflow.is_some(),
            layout.is_some(),
            axes.resolved.dark,
        );
        crate::scene_painter::paint(painter, egui::Pos2::ZERO, &background_prims, &axes);
        let Some(layout) = layout else {
            self.frame.clear_empty();
            return;
        };
        let tape_range = self
            .orderflow
            .as_ref()
            .and_then(OrderflowView::tape_price_range);
        let chart_rect = layout.chart_rect;
        let (edge, axis_side) = (
            self.core.live_frame(centre, chart_rect.height()),
            self.axis_side(),
        );
        self.core.measure_inside_tags(&self.frame.axis_metrics);
        let Some((auto_range, flip_span)) = layout.fit_price(
            self.core.series.bar_slices(),
            tape_range,
            self.frame.auto_range,
        ) else {
            return;
        };
        self.core.follow_price(axis_side, auto_range, edge);
        let scales = [LaneSide::Trail, LaneSide::Tape].map(|side| {
            let own = layout.areas.side_rect(side);
            (self.price_view_of(side)).scale(auto_range, own.top(), own.bottom())
        });
        let frame = layout.draw_frame(
            painter,
            self.core.series.bar_slices(),
            scales[axis_side as usize],
            start.canvas_background,
        );
        let (axis_x, div) = (layout.areas.price_gutter.left(), self.frame.lane_divider_x);
        let areas = &layout.areas;
        let sides = areas.sides;
        let [levels_scale, strip_scale] = sides.tag_scales(flow_rect(chart_rect), axis_x, scales);
        let pointed = self.pointed_side();
        let pointer_scale = scales[pointed as usize];
        // Where the pointer's own side draws its crosshair and writes its price.
        let pointed_at = (areas.side_rect(pointed), areas.side_gutter(pointed).left());
        if let Some(wait) = self.price_view_of(axis_side).moves_in() {
            let wait = std::time::Duration::from_secs_f64(wait);
            painter.ctx().request_repaint_after(wait);
        }

        // Resting liquidity is the bottom visual layer. Projection is pure with
        // respect to candles and uses the same bar-warped viewport coordinates.
        let mut flow = FlowFrame::new(
            renderers,
            &frame,
            layout.lane_width_px(),
            &frame.view,
            self.price_view_of(axis_side).is_inverted(),
        );
        let demand = self.layer_read().projection_demand();
        (self.core.orderflow.iter_mut()).for_each(|flow| flow.note_feed_gaps(chrome.feed_gaps));
        flow.project(
            self.core.orderflow.as_mut(),
            demand,
            &self.core.series.state,
            &frame,
        );
        flow.heatmap(self.core.orderflow.as_ref());
        let depth_visible = self
            .orderflow
            .as_ref()
            .is_some_and(OrderflowView::depth_visible);

        let heat_first_slot = flow.first_heat_slot(|| depth_visible && self.wants_range_profile());
        // Read before the drawings are borrowed mutably below.
        let partial_bucket_slot = self.partial_bucket_slot();
        refresh_drawing_folds(
            &mut self.core.drawings,
            &quantick_drawings::frvp::RefreshInputs {
                state: &self.core.series.state,
                budget: super::frame_stages::fold_budget(),
                prefix: frame.prefix,
                partial_ladder: self.core.presentation.footprint.live_ladder(),
                partial_version: self.core.presentation.footprint.live_version,
                blocked: start.footprint_blocked,
                side_inferred: chrome.side_inferred,
                heat_first_slot,
                draft_hover_bar: self.core.gestures.hover.map(|point| point.bar),
                partial_bucket_slot,
            },
            painter.ctx(),
        );

        let trail_at = (chart_rect, areas.side_gutter(axis_side));
        self.frame.last_price = self.last_price(&frame, &frame.scale, trail_at, chrome);
        let book = flow.book_start(self.core.orderflow.as_ref());
        let AxisChips {
            compass,
            price: price_claims,
            time: time_chip,
        } = self.axis_claims(&frame, (&pointer_scale, pointed_at.0), chrome);
        // Share the levels between grid claims and gutter marks; retain the allocation.
        let mut levels = std::mem::take(&mut self.price_axis_levels);
        self.fill_price_axis_levels(&frame, &levels_scale, chrome, &mut levels);

        // Grid + price labels first, behind the candles. Labels anchor on the
        // gutter's edge, past the live strip when one is shown.
        let claims = PriceAxisClaims {
            marks: price_claims,
            levels: &levels,
        };
        // The vertical grid stands where the time labels do; tape only has none.
        let time_marks = self.time_marks(&frame, chrome);
        let time_grid_xs = match chrome.style.canvas.time_grid_rgba() {
            Some(_) if !layout.tape_only => time_marks.iter().map(|mark| mark.x).collect(),
            _ => Vec::new(),
        };
        let grid = |chart_rect, axis_x, scale, time_grid_xs| {
            renderers.grid(&mut GridPass {
                painter,
                chart_rect,
                axis_x,
                scale,
                claims: &claims,
                style: chrome.style,
                flow: self.core.orderflow.is_some(),
                time_grid_xs,
            });
        };
        if let Some(inner) = areas.inner_gutter() {
            let trail = areas.side_rect(LaneSide::Trail);
            grid(trail, inner.left(), &scales[0], &time_grid_xs);
            grid(areas.side_rect(LaneSide::Tape), axis_x, &scales[1], &[]);
        } else {
            grid(chart_rect, axis_x, &frame.scale, &time_grid_xs);
        }
        // The day rule over the grid, under the candles; none in tape-only.
        let day_turns = self.day_turns(frame.start..frame.end, chrome.style, chrome.tz);
        if let Some(turns) = day_turns.as_deref().filter(|_| !layout.tape_only) {
            renderers.day_rule(&mut crate::pane::render_registry::DayRulePass {
                painter: &painter.with_clip_rect(frame.history_rect),
                history: frame.history_rect,
                total: frame.total,
                candle_width: frame.cw,
                viewport: &frame.view,
                turns,
            });
        }

        let history = HistoryStage {
            renderers,
            frame: &frame,
            clip: painter.with_clip_rect(layout.history_rect),
            viewport: &frame.view,
            dress: CandleDress::resolve(
                &self.presentation.footprint,
                chrome.footprint,
                chrome.style.candles,
                (
                    start.footprint_paints,
                    frame.cw,
                    theme::get(painter.ctx()).footprint_text.width_scale(),
                ),
            ),
        };
        let mut carved = std::mem::take(&mut self.frame.bands);
        let mut covered = std::mem::take(&mut self.frame.covered);
        covered.clear();
        let clear_depth = flow.projected() && depth_visible;
        if !layout.tape_only {
            // The footprint dresses only the bars it has a ladder for.
            let ladders = self.presentation.footprint.ladder_slots(
                frame.prefix.len(),
                self.core.series.state.bar_footprints(),
                frame.partial_visible.map(|_| frame.closed_total),
            );
            let base = &chrome.style.candles;
            let mut candle_pass =
                history.candle_pass(&self.core.indicators, clear_depth, base, ladders);
            candle_pass.pixel = quantick_chart::candle_pixels::pixel_bodies(
                self.core.orderflow.is_some(),
                history.dress.faded.is_some() || history.dress.candle_lane > 0.0,
            );
            renderers.candle_clear(&mut candle_pass);
            // Only price-band background drawings may precede candle/indicator scales.
            self.carve_bands(&layout, &mut carved);
            let price_band = carved.get(..1).unwrap_or_default();
            let anchors = chrome.strategies.anchors(self.core.id);
            self.paint_drawing_bands(&frame, price_band, DrawPass::UnderCandles, anchors);
            // Candle fills, outlines and wicks share one pass beneath bubbles.
            renderers.candles(&mut candle_pass);
            if frame.scale.inside_tags().is_some() {
                // Whole-pixel candles are painted wider than the slot.
                let body = candle_pass.pixel_run().map_or(0, |run| run.widths().body);
                let painted = body as f32 / frame.painter.ctx().pixels_per_point() / 2.0;
                candle_pass.bars(|at, bar, _| {
                    let mut slot = candle_pass.slot(at);
                    slot.half_width = slot.half_width.max(painted);
                    covered.candle(slot, bar, &frame.scale);
                });
            }
            if flow_execution {
                flow.regional_context(
                    self.core.orderflow.as_ref(),
                    start.footprint_paints.then_some(frame.canvas_background),
                );
            }
            if start.footprint_paints || start.candle_aggression {
                let mut clock = quantick_shell_runtime::metrics::StageClock::start();
                history.footprint(
                    &mut self.core.presentation.footprint,
                    &self.core.series.state,
                    chrome,
                    depth_visible,
                    &start,
                );
                if let Some(orderflow) = self.core.orderflow.as_ref() {
                    clock.ended(FrameStage::Footprint, None);
                    orderflow.record_stages(clock.laps());
                }
            }
            if flow_execution {
                flow.regional_aggressions();
                flow.regional_perimeters();
            }
            history.overlay(&self.core.indicators);
        }
        let grid = grid_color(chrome.style);
        let guide_x = layout.indicator_guide_x;
        history.indicator_panes(&mut self.core.indicators, guide_x, grid);
        flow.aggressions(self.core.orderflow.as_ref());
        let strip = frame.areas.live_strip.map_or(frame.scale, |s| {
            pane_split::span_scale(flow_rect(s), axis_x, sides.tape_only, div, scales)
        });
        flow.strip(
            self.core.orderflow.as_mut(),
            &frame,
            &strip,
            self.core.series.state.partial_footprint(),
        );

        self.frame.picked_trade = None;
        if layout.tape_only {
            carved.clear();
        } else {
            self.paint_drawings_over(&frame, &layout, &mut carved, chrome);
            self.paint_band_hint(painter);
            self.frame.picked_trade = self.paint_trade_marks(&frame, chrome);
        }
        self.frame.bands = carved;
        super::lane_rail::paint_lane_rail(self, painter, chart_rect);
        let numbers = crate::scene_painter::reserve(painter);
        let (hud_anchor, chips) = self.paint_paper(&frame, scales, chrome);
        self.paper_hud_anchor = hud_anchor.map(|(rect, scale)| (pixel_rect(rect), scale));
        let heights = claims.heights().chain(chips.iter().copied());
        self.paint_strip_numbers(&frame, &strip_scale, heights, (numbers, &mut covered));
        self.paint_axis_marks(
            &frame,
            scales,
            &levels,
            (time_chip, book),
            chrome,
            (&time_marks, &mut covered),
        );
        self.frame.covered = covered;
        let clock = layout
            .native_tape
            .then(|| layout.live_lane.map(|lane| (lane.end_ms, chrome.tz)))
            .flatten();
        if let Some(reference_ms) = self.paint_lane_time_axis(&frame, clock) {
            self.frame.lane_reference_ms = Some(reference_ms);
        }
        let nothing_in_view = nothing_in_view(&frame);
        let pointer = (&pointer_scale, compass.as_ref());
        self.paint_canvas_chrome(&frame, pointed_at, nothing_in_view, pointer, chrome);

        self.price_axis_levels = levels;

        // Cache the auto range + height for next frame's input handler, which
        // runs before the draw and needs them for pixel↔price conversion.
        self.frame.auto_range = Some(auto_range);
        self.frame.flip_span = Some(flip_span);
        self.frame.chart_height = chart_rect.height();
        self.frame.chart_top = chart_rect.top();
    }

    /// Reset the frame's published values and snapshot the footprint ladders.
    fn begin_frame(
        &mut self,
        painter: &egui::Painter,
        area: egui::Rect,
        chrome: &PaneChrome<'_>,
    ) -> FrameStart {
        self.paper_hud_anchor = None;
        self.frame.last_price = None;
        self.core.presentation.footprint.lod.words = None;
        // Published before anything can return early, so an empty pane still
        // says where it is.
        self.frame.area = Some(pixel_rect(area));
        let canvas_background = background_color(chrome.style);

        // The ladders accumulate only while the footprint layer or a
        // fixed-range profile consumes them; the first frame after a switch-on
        // refolds the retained trades, once. Then adopt the book engine's
        // capture bucket as the row grid. Both before the frame borrows the bar
        // slices, and no-ops on a frame where nothing changed.
        let footprint_blocked = self
            .layer_blocked(ChartLayer::Footprint, chrome.capabilities)
            .is_some();
        let candle_aggression = quantick_layers::LayerState::candle_summary(
            self.layer_facts(Some(chrome.capabilities)),
            self.layer_switched_on(ChartLayer::Bubbles, chrome.style),
            self.layers.requested(ChartLayer::CandleAggression),
        );
        let footprint_on = ((self.presentation.footprint.visible || self.wants_range_profile())
            && !footprint_blocked)
            || candle_aggression;
        let mut replay = self.core.series.set_footprint_enabled(footprint_on);
        // Accumulating is not painting: a range profile turns the ladders on
        // without asking for the layer, so the switch above never dresses a
        // candle, or bars fade for a layer that draws nothing. Computed before
        // the frame borrows fields out of `self`.
        let footprint_paints =
            self.layer_visible(ChartLayer::Footprint, chrome.style) && !footprint_blocked;
        if footprint_on
            && let Some(base) = self
                .orderflow
                .as_mut()
                .map(OrderflowView::capture_grouping_now)
                .or_else(|| {
                    candle_aggression
                        .then(|| self.core.series.state.tape_price_step())
                        .flatten()
                })
        {
            replay = replay.or(self.core.series.set_footprint_group(base));
        }
        self.apply_series_effects(replay);
        if footprint_on {
            let now = painter.ctx().input(|i| i.time);
            let closed_total =
                self.core.series.history_prefix.len() + self.core.series.state.bars().len();
            self.core.presentation.footprint.snapshot_live_ladder(
                self.core.series.state.partial_footprint(),
                closed_total,
                now,
            );
        }
        FrameStart {
            canvas_background,
            footprint_blocked,
            footprint_paints,
            candle_aggression,
        }
    }

    /// The frame's geometry: the plot split, the live lane, the history
    /// pane beside it and the clamped viewport's visible slots. `None` for an
    /// empty series: the connection overlay speaks for an empty pane.
    pub(super) fn lay_out(
        &mut self,
        area: egui::Rect,
        capabilities: FeedCapabilities,
    ) -> Option<FrameLayout> {
        self.sync_price_axis_mode();
        let closed_total = self.series.history_prefix.len() + self.series.state.bars().len();
        let total = closed_total + usize::from(self.series.state.partial().is_some());
        let mut areas = self.plot_areas(area, capabilities);
        // Indicator panes claimed the bottom band inside `plot_split`, so the
        // rect the candles scale to is the same one the input handler uses.
        let chart_rect = areas.chart;
        self.frame.price_gutter = Some(pixel_rect(areas.price_gutter));
        // What orders are priced by: the split the trader is looking at.
        self.frame.sides = areas.sides;
        let indicator_guide_x = self
            .hover_pos
            .filter(|position| chart_rect.contains(pos(*position)))
            .map(|position| position.x);
        // Tape only: the tape is the whole canvas and the candles get none of
        // it, even before the tape has a live edge to run to. The native tape
        // beside the candles keeps its share and fits the shared price axis.
        let (tape_only, native_tape) = self.tape_modes();
        let live_lane = self.lay_out_lane(chart_rect);
        // Beside the tape the strip is the trail's: every candle edge stops at it.
        let strip_px = self.live_strip_width(capabilities);
        let gutter_px = areas.price_gutter.width();
        let split = self.split_panes(chart_rect, areas.time_strip.top(), (strip_px, gutter_px));
        areas.live_strip = split.live_strip.map(EguiRect::egui).or(areas.live_strip);
        self.split_time_strips(&areas);
        if total == 0 {
            return None;
        }
        let history_rect = split.history.egui();

        // The projection margin is enforced here, against the rect the candles
        // are drawn in, not in the input handler: the window also moves with no
        // gesture at all (a resize, the lane divider, a collapsed pane). Pushed
        // fully left, the newest bar stops at the left edge and the rest is
        // empty canvas to project into.
        //
        // Hidden by tape only, the candles keep the view the trader left for
        // their return, unclamped, and the frame reads the live edge instead: the
        // price axis fits the tape, not a stale window.
        let width = history_rect.width();
        if !tape_only {
            self.model.viewport.clamp_to_window(width, total);
        }
        let view = self.shown_viewport();
        let (start, end) = view.visible_range(width, total);
        // The candles beside the tape also give their own gutter its width.
        let strip = self.beside_strip_width(capabilities) + gutter_px;
        let fit_width = pane_split::fit_width(tape_only, chart_rect.width(), strip, width);
        // The lane setting's band, on screen yet or not.
        let tape_padding_px = self.orderflow.as_ref().map_or(0.0, |view| {
            let tape = areas.side_rect(LaneSide::Tape);
            let (width, height) = (chart_rect.width(), tape.height());
            TapeHorizontalGeometry::native_price_inset_px(view.cached_config(), width, height)
        });
        Some(FrameLayout {
            fit_slots: view.visible_range(fit_width, total),
            areas,
            chart_rect,
            history_rect,
            live_lane,
            total,
            closed_total,
            start,
            end,
            view,
            cw: view.candle_width(),
            indicator_guide_x,
            tape_only,
            native_tape,
            // The lane setting's band, on screen yet or not.
            tape_padding_px,
        })
    }

    /// The live lane: a pane of its own, pinned to the right edge of the
    /// chart, showing a fixed window of market time that always ends at now.
    /// Fixed width, fixed pixels-per-ms: a print enters at the right edge and
    /// slides left until it leaves into the slot of its own bar.
    ///
    /// It belongs to the tape, not to the forming bar, so a bar close never
    /// empties it. And it is a pane, not a reservation inside the viewport, so
    /// panning and zooming move the candles beside the tape and never the tape:
    /// the most recent prints stay on screen.
    fn lay_out_lane(&mut self, chart_rect: egui::Rect) -> Option<LiveLane> {
        // Band and live edge in one look at the published book: a second read
        // would put another worker-mutex wait on the render thread.
        let live_lane = self
            .orderflow
            .as_mut()
            .and_then(|orderflow| orderflow.live_lane(chart_rect.width()));
        self.frame.chart_rect = Some(pixel_rect(chart_rect));
        live_lane
    }

    /// The frame's [`PaneSplit`] of `chart`, its divider and the candles' edge
    /// published. Everything left of the divider is the candles' pane: they pan
    /// and zoom inside it exactly as they did when it was the whole chart.
    fn split_panes(&mut self, chart: egui::Rect, strip_top: f32, widths: (f32, f32)) -> PaneSplit {
        let lane = super::lane_rail::lane(self);
        let split = pane_split::resolve(flow_rect(chart), strip_top, lane, widths);
        self.frame.lane_divider_x = split.lane_divider_x;
        self.frame.candles_right = split.candles_right;
        split
    }

    /// The time strip split at the divider the lane stands at now, published. Input splits it
    /// after the divider's drag and paint after the lane's layout, so input hit-tests the
    /// strips the same frame paints.
    pub(super) fn split_time_strips(
        &mut self,
        areas: &PlotAreas,
    ) -> (egui::Rect, Option<egui::Rect>) {
        let divider = pane_split::divider(flow_rect(areas.chart), super::lane_rail::lane(self));
        let (history_strip, lane_strip) = split_time_strip(areas.time_strip, divider);
        self.frame.time_strip = Some(pixel_rect(history_strip));
        self.frame.lane_time_strip = lane_strip.map(pixel_rect);
        (history_strip, lane_strip)
    }

    /// Drawings sit above market layers and remain anchored to chart space,
    /// not the screen, while the viewport moves beneath them, and the quick
    /// range rides with them.
    ///
    /// Re-carved, not reused: the pass under the candles ran before the
    /// indicator panes drew, and every band's scale is written *by* that
    /// draw — which is the invariant this whole feature rests on. Into the
    /// pane's own buffer: same geometry as the input pass computed, no
    /// container allocated, and what the tab's shared projection reads
    /// afterwards.
    fn paint_drawings_over(
        &self,
        frame: &DrawFrame<'_>,
        layout: &FrameLayout,
        carved: &mut Bands,
        chrome: &mut PaneChrome<'_>,
    ) {
        self.carve_bands(layout, carved);
        let anchors = chrome.strategies.anchors(self.id);
        self.paint_drawing_bands(frame, carved, DrawPass::OverCandles, anchors);
        self.quick_range_view(chrome.tab, chrome.side).draw(
            frame.painter,
            carved,
            frame.right,
            frame.total,
            chrome,
        );
    }

    /// Carve the drawing bands — the price band and one per indicator pane —
    /// into `out`, against this frame's scales.
    fn carve_bands(&self, layout: &FrameLayout, out: &mut Bands) {
        crate::bands::BandGeometry {
            auto_range: self.frame.auto_range,
            price_view: self.price_view_of(LaneSide::Trail),
            candles_right: self.frame.candles_right,
            indicators: &self.indicators,
            price_label: &self.price_band_label,
        }
        .carve(&layout.areas, out);
    }

    /// One drawing pass over `bands`, each band numbered by its place in the
    /// carve.
    fn paint_drawing_bands(
        &self,
        frame: &DrawFrame<'_>,
        bands: &[Band],
        pass: DrawPass,
        anchors: Option<&crate::strategy_anchors::StrategyAnchors>,
    ) {
        let none = crate::strategy_anchors::StrategyAnchors::default();
        let anchors = anchors.unwrap_or(&none);
        for (index, band) in bands.iter().enumerate() {
            DrawingPass {
                painter: frame.painter,
                band,
                band_index: index,
                drawings: &self.drawings,
                projection: self.drawing_projection(),
                history_right: frame.right,
                total: frame.total,
                pass,
                content_editing: self.gestures.content_editing,
                hover: self.gestures.hover,
            }
            .paint(self.layer_renderers, anchors, self.closed_slots());
        }
    }

    /// The drawings' price-axis levels, refilled into the pane's retained
    /// container — lent to the axis as a slice, so the claims list stays the
    /// chips the axis draws itself and never spills onto the heap.
    fn fill_price_axis_levels(
        &self,
        frame: &DrawFrame<'_>,
        scale: &PriceScale,
        chrome: &PaneChrome<'_>,
        levels: &mut Vec<PriceAxisLevel>,
    ) {
        if self.layer_read().effective(
            ChartLayer::Drawings,
            self.layer_switched_on(ChartLayer::Drawings, chrome.style),
            chrome.capabilities,
        ) {
            super::price_axis::price_axis_levels(
                &self.drawing_projection(),
                &self.drawings,
                frame.chart_rect,
                frame.right,
                frame.total,
                scale,
                levels,
            );
        } else {
            levels.clear();
        }
    }

    /// Which band the next anchor lands in, said the way the split view
    /// already says which pane has focus: one accent hairline on the top
    /// edge. Painted after the drawings so a dense band cannot bury it.
    fn paint_band_hint(&self, painter: &egui::Painter) {
        if let Some(hint) = self.gestures.band_hint {
            let palette = theme::get(painter.ctx());
            let prim =
                quantick_chart::pane_scene::band_hint_prim(hint.left(), hint.right(), hint.top());
            crate::scene_painter::paint(painter, egui::Pos2::ZERO, &[prim], &palette);
        }
    }

    /// `frame`'s painter over each stretch of [`pane_split::mark_spans`], beside
    /// the span it paints.
    fn mark_painters(
        &self,
        frame: &DrawFrame<'_>,
        scales: [PriceScale; 2],
    ) -> impl Iterator<Item = (egui::Painter, pane_split::MarkSpan)> {
        let painter = frame.painter.clone();
        pane_split::mark_spans(
            flow_rect(painter.clip_rect()),
            frame.areas.price_gutter.left(),
            frame.areas.sides,
            flow_rect(frame.chart_rect),
            scales,
        )
        .map(move |span| (painter.with_clip_rect(span.clip.egui()), span))
    }

    /// The newest close on `scale`, while its layer is on.
    fn last_price(
        &self,
        frame: &DrawFrame<'_>,
        scale: &PriceScale,
        (chart, gutter): (egui::Rect, egui::Rect),
        chrome: &PaneChrome<'_>,
    ) -> Option<LastPrice> {
        let bar = (frame.partial.or_else(|| frame.closed.last()))
            .filter(|_| self.layer_visible(ChartLayer::LastPrice, chrome.style))?;
        let ctx = frame.painter.ctx();
        let (axes, surface) = (theme::axes(ctx), theme::get(ctx));
        let axis = PriceAxis {
            chart: flow_rect(chart),
            axis_x: gutter.left(),
            scale,
        };
        let past = |strip| self.frame.past_button(flow_rect(strip));
        let row = past(
            frame
                .areas
                .time_strip
                .with_max_x(frame.areas.price_gutter.right()),
        );
        // A jump-to-live chip keeps its room: the tape's, or the candles' own.
        let away = !self.tape_modes().0 && !self.model.viewport.follows_live();
        let held = super::lane_rail::held_tape_strip(self);
        let held = held.or(away.then_some(frame.areas.time_strip)).map(past);
        let row = quantick_chart::pane_bands::past_live_chip(row, held);
        // So does the warning of a stale tape.
        let lag = (self.orderflow.as_ref()).map_or((0, None), |flow| {
            (flow.live_lane_window_ms(frame.closed), flow.tape_age())
        });
        let measure = FontMeasure(ctx, &axes);
        let row = past_lag_warning(row, self.tape_strip(frame).map(past), lag, &measure);
        let progress = (chrome.price_tag).reading(|at| self.series.state.bar_progress_at(at));
        Some(LastPrice::of(
            &axis,
            row,
            (bar, progress),
            &chrome.style.candles,
            &surface.resolved,
            ctx.pixels_per_point(),
            &measure,
        ))
    }

    /// The tape's part of the time row; a closed tape leaves it to the rail: no labels.
    fn tape_strip(&self, frame: &DrawFrame<'_>) -> Option<egui::Rect> {
        let view = (self.orderflow.as_ref()?.cached_config().live_lane).shown_view();
        split_time_strip(frame.areas.time_strip, self.frame.lane_divider_x)
            .1
            .filter(|_| view != LaneView::CandlesOnly)
    }

    /// A closed axis's prices, in `slot` under every tag and clear of the `heights` they take,
    /// while the pointer is where that axis is grabbed.
    fn paint_strip_numbers(
        &self,
        frame: &DrawFrame<'_>,
        scale: &PriceScale,
        heights: impl Iterator<Item = f32> + Clone,
        (slot, covered): (egui::layers::ShapeIdx, &mut CoveredPrices),
    ) {
        let (ctx, gutter) = (frame.painter.ctx(), frame.areas.price_gutter);
        let band = gutter.with_min_x(grab_left(flow_rect(gutter)));
        let over = |at| band.contains(at) && ctx.layer_id_at(at) == Some(frame.painter.layer_id());
        if !ctx.pointer_hover_pos().is_some_and(over) {
            return;
        }
        let axis = PriceAxis {
            chart: flow_rect(frame.areas.plot()),
            axis_x: gutter.left(),
            scale,
        };
        let palette = theme::axes(ctx);
        let measure = FontMeasure(ctx, &palette);
        let ground = crate::scene_painter::premultiplied(frame.canvas_background);
        let prims = strip_numbers(&axis, ground, &palette.resolved, heights, &measure);
        let prims = covered.uncovered(&prims);
        let shapes =
            crate::scene_painter::shapes(frame.painter, egui::Pos2::ZERO, &prims, &palette);
        frame.painter.set(slot, egui::Shape::Vec(shapes));
    }

    /// Simulated orders and the position sit above the drawings: they are
    /// operational state, read against the last price painted next. The
    /// unclipped painter carries their chips into the gutter. Both panes
    /// paint them — one market, one set of price levels, and a level is as
    /// true on the 5-minute context as it is on the flow chart. Prices out
    /// of a pane's visible range simply do not draw.
    ///
    /// Switched off, they are only unpainted: the orders keep working and
    /// the dock keeps listing them (see the layer's hint). Returns where the
    /// position HUD anchored, for the pane to publish, and the rows the price
    /// chips took.
    fn paint_paper(
        &self,
        frame: &DrawFrame<'_>,
        scales: [PriceScale; 2],
        chrome: &mut PaneChrome<'_>,
    ) -> (Option<(egui::Rect, PriceScale)>, Vec<f32>) {
        let mut chip_rows = Vec::new();
        if !self.layer_visible(ChartLayer::PaperTrading, chrome.style) {
            return (None, chip_rows);
        }
        let chart_rect = frame.chart_rect;
        // The last-price chip's row, which the paper chips dodge: at the instant
        // a market order fills the entry *is* the last price, and two chips on
        // one pixel mangle the only persistent position statement.
        let reserved_chip_y =
            (self.frame.last_price.as_ref()).and_then(|last| last.claims.first().copied());
        // Tags anchor in the band the input pass tests their ✕ against.
        let candles = crate::bands::drawing_area(chart_rect, self.frame.candles_right);
        // Hover affordances paint only on the pane whose pointer feeds the paper input, and
        // not under an armed drawing tool (its press draws); others keep display-only tags.
        let drawing = chrome.toolrail.tool().drawing_tool().is_some();
        let axis_scale = scales[self.axis_side() as usize];
        let areas = frame.areas;
        let band = order_tag_band(flow_rect(candles), flow_rect(chart_rect), Some(&axis_scale));
        // The hand reads the side it aims or drags on, as the input pass did.
        let aim = (chrome.paper.desk.gesture.cmd_preview).filter(|_| chrome.paper_takes_input);
        let under = (self.hover_pos).and_then(|at| self.side_at(pos(at)));
        let hand = aim.map_or(self.hand_side(under) as usize, |aim| aim.tape.into());
        for (painter, span) in self.mark_painters(frame, scales) {
            self.layer_renderers.paper(&mut PaperPass {
                paper: chrome.paper,
                painter: &painter,
                rect: areas.sides.reach(flow_rect(chart_rect), span.side).egui(),
                tag_right: band.right,
                gutter: areas.side_gutter(span.side),
                scale: span.scale,
                hand_scale: scales[hand],
                tag_scale: span.tags,
                reserved_chip_y,
                pointer: (self.hover_pos.map(pos))
                    .filter(|at| !drawing && !on_scaled_plot(frame.areas, *at)),
                takes_input: chrome.paper_takes_input,
                // The rows the strip numbers, past the outer gutter's edge, stand aside for.
                chip_rows: (span.clip.right >= areas.price_gutter.left()).then_some(&mut chip_rows),
            });
        }
        let hud_anchor = (chrome.paper_hud_here).then_some((chart_rect, axis_scale));
        (hud_anchor, chip_rows)
    }

    /// The lane's own time axis, under the tape. Returns this frame's automatic
    /// reference, from the same bars the axis is drawn from, for the tape menu's
    /// "follows the bars" entry; `None` without a tape. `clock`, the live edge
    /// and the zone, labels the tape's own clock under the native tape.
    fn paint_lane_time_axis(
        &self,
        frame: &DrawFrame<'_>,
        clock: Option<(i64, quantick_engine::civil::TzOffset)>,
    ) -> Option<i64> {
        let orderflow = self.orderflow.as_ref()?;
        let lane_strip = self.tape_strip(frame);
        // Its left end stays the tape's own, which the clock is laid out from.
        let free_from = lane_strip.map_or(0.0, |at| self.frame.past_button(flow_rect(at)).left);
        let lane_strip = lane_strip.map(|at| {
            self.frame
                .time_text(flow_rect(at))
                .egui()
                .with_min_x(at.left())
        });
        let clock = clock.map(|(end_ms, tz)| {
            let geometry = quantick_orderflow::projection::TapeHorizontalGeometry::resolve(
                // The tape's own width: beside a narrow axis its strip ends sooner,
                // at the pane's free corner.
                lane_strip.map_or(0.0, |strip| frame.chart_rect.right() - strip.left()),
                frame.areas.side_rect(LaneSide::Tape).height(),
                &orderflow.cached_config().bubbles,
            );
            (end_ms, tz, geometry)
        });
        LaneTimeAxisPass {
            painter: frame.painter,
            lane_strip,
            window_ms: orderflow.live_lane_window_ms(frame.closed),
            tape_age: orderflow.tape_age(),
            clock,
            free_from,
        }
        .paint();
        Some(reserved_span_ms(frame.closed))
    }
}

impl ChartPane {
    /// What the axes stand aside for this frame: the pointer compass, the
    /// price chips (compass, armed crosshair, last price) and the time tag.
    ///
    /// Decided once, before either axis labels itself, so the two surfaces
    /// cannot disagree about where a chip lands. `pointer_scale` is the price scale of the side under the pointer.
    pub(super) fn axis_claims(
        &self,
        frame: &DrawFrame<'_>,
        (pointer_scale, pointed): (&PriceScale, egui::Rect),
        chrome: &PaneChrome<'_>,
    ) -> AxisChips {
        let &DrawFrame {
            painter,
            areas,
            chart_rect,
            right,
            total,
            scale,
            ..
        } = frame;
        // What the compass will say, decided once, before either axis labels
        // itself: both stand aside where a chip is going to land.
        let compass = {
            let price_on = self
                .layer_visible(quantick_layers::ChartLayer::PointerPrice, chrome.style)
                || chrome.toolrail.tool().shows_pointer_price();
            let time_on =
                self.layer_visible(quantick_layers::ChartLayer::PointerTime, chrome.style);
            let bar = if price_on || time_on {
                self.hover_pos.and_then(|pointer| {
                    self.series_read()
                        .pointer_bar(&frame.view, pointer.x, right, total)
                })
            } else {
                None
            };
            super::PointerCompass::resolve(
                self.hover_pos.map(|at| [at.x, at.y]),
                flow_rect(pointed),
                pointer_scale,
                bar,
                [price_on, time_on],
                chrome.toolrail.tool() == Tool::Crosshair
                    || chrome.paper.aiming()
                    || self.label_takes_price(chart_rect, pointer_scale, chrome),
            )
        };
        // The candles' own segment of the time axis: past the lane divider the
        // strip is the tape's rolling window, which labels itself.
        let (history_strip, _) = split_time_strip(areas.time_strip, self.frame.lane_divider_x);
        let history_strip = self.frame.time_text(flow_rect(history_strip));
        // Every claim below repeats its painter's own gate: a claim for a chip
        // that is not drawn is a round number silently missing from the axis.
        let axes = theme::axes(painter.ctx());
        let measure = FontMeasure(painter.ctx(), &axes);
        let chart = flow_rect(chart_rect);
        let tag = |y, two_lines| pointer_compass::tag_claims(chart, y, two_lines, &measure);
        let mut price_claims = super::price_axis::AxisClaims::new();
        let mut time_chip = None;
        if let Some(compass) = compass.as_ref() {
            if compass.price {
                price_claims.extend(tag(compass.readout.position[1], false));
            }
            if compass.time {
                time_chip =
                    pointer_compass::time_tag(history_strip, &compass.readout, chrome.tz, &measure)
                        .map(|(chip, _)| chip);
            }
        }
        // The armed crosshair writes its own price tag on this axis, with no
        // compass involved: a chip like any other, and the axis stands aside.
        if chrome.toolrail.tool() == Tool::Crosshair
            && self.layer_visible(ChartLayer::Crosshair, chrome.style)
            && let Some(pointer) = self.hover_pos.filter(|at| pointed.contains(pos(*at)))
        {
            price_claims.extend(tag(pointer.y, false));
        }
        let last = self.frame.last_price.iter();
        price_claims.extend(last.flat_map(|last| last.claims.iter().copied()));
        let paper = self.layer_visible(ChartLayer::PaperTrading, chrome.style);
        let marks = quantick_ui_model::price_marks::rows(&*chrome.paper, scale);
        price_claims.extend(marks.filter(|_| paper));
        AxisChips {
            compass,
            price: price_claims,
            time: time_chip,
        }
    }

    /// The closed trades the pane's "Show trades" and the ledger's pick ask for, between the
    /// drawings and the live paper lines; answers where the picked trade's marks stand.
    pub(super) fn paint_trade_marks(
        &self,
        frame: &DrawFrame<'_>,
        chrome: &PaneChrome<'_>,
    ) -> Option<[[f32; 2]; 2]> {
        let &DrawFrame {
            painter,
            chart_rect,
            right,
            total,
            scale,
            canvas_background,
            ..
        } = frame;
        let account = chrome.paper.account();
        let shown = self.price_view_of(LaneSide::Trail).trades();
        let (trades, selected) = account.chart_trades(shown);
        let palette = crate::theme::get(painter.ctx());
        let frame = trade_scene::TradeFrame {
            chart: crate::scene_painter::flow_rect(chart_rect),
            scale: &scale,
            background: crate::scene_painter::premultiplied(canvas_background),
            pointer: self.hover_pos.map(|at| [at.x, at.y]),
            tz: chrome.tz,
            pnl: account.symbol_pnl(),
            prices: account.prices(),
            theme: &palette.resolved,
        };
        // Only where this pane's own bars reach the fill's instant, never the
        // clamping `slot_at_time`: a trade the tape has not got to has no bar
        // to stand on. The window once, not once per fill.
        let covered = self.covered_window();
        let axes = trade_scene::TradeAxes {
            slot_at_time: &|ms| {
                covered
                    .filter(|(oldest, newest)| ms >= *oldest && ms <= *newest)
                    .and_then(|_| self.slot_at_time(ms))
            },
            x_at_slot: &|slot| self.model.viewport.x_center(slot, right, total),
        };
        self.layer_renderers
            .trades(&mut super::render_registry::TradesPass {
                painter,
                frame: &frame,
                trades: &trades,
                selected,
                axes: &axes,
            });
        trade_scene::picked_marks(&frame, &trades, selected, &axes)
    }

    /// This frame's time labels, laid out once for the strip and the
    /// vertical grid that stands at their places.
    pub(super) fn time_marks(
        &self,
        frame: &DrawFrame<'_>,
        chrome: &PaneChrome<'_>,
    ) -> crate::pane::render_registry::StripMarks {
        self.time_strip(frame, chrome, None, None).marks()
    }

    /// The time strip this frame, standing aside for the pointer's `chip`.
    fn time_strip<'s>(
        &'s self,
        frame: &'s DrawFrame<'_>,
        chrome: &'s PaneChrome<'_>,
        chip: Option<TimeChip>,
        book: Option<quantick_chart::flow_scene::uncovered::BookStart>,
    ) -> crate::pane::render_registry::TimeStripPass<'s> {
        crate::pane::render_registry::TimeStripPass {
            painter: frame.painter,
            strip: frame.areas.time_strip,
            start: frame.start,
            end: frame.end,
            total: frame.total,
            chips: [
                chip,
                (self.frame.last_price.as_ref())
                    .and_then(|last| last.chip.as_ref())
                    .map(RowChip::claim),
            ],
            style: chrome.style,
            tz: chrome.tz,
            candles_right: (self.frame.candles_right).unwrap_or(frame.chart_rect.right()),
            viewport: &frame.view,
            series: self.series_read(),
            book,
            free_from: (self.frame)
                .past_button(flow_rect(frame.areas.time_strip))
                .left,
        }
    }

    /// The axis marks and the candles' own dividers: the trader's levels and
    /// the last price on the gutter, the venue seam, the backfill boundary,
    /// the feed gaps, and the time strip.
    pub(super) fn paint_axis_marks(
        &self,
        frame: &DrawFrame<'_>,
        scales: [PriceScale; 2],
        levels: &[PriceAxisLevel],
        (time_chip, book): (
            Option<TimeChip>,
            Option<quantick_chart::flow_scene::uncovered::BookStart>,
        ),
        chrome: &PaneChrome<'_>,
        (time_marks, covered): (
            &crate::pane::render_registry::StripMarks,
            &mut CoveredPrices,
        ),
    ) {
        let &DrawFrame {
            painter,
            history_rect,
            total,
            cw,
            ..
        } = frame;
        // Above the flow layers, on the unclipped painter so the chip reaches
        // the gutter. The trader's own levels first and the market's price over
        // them: when price arrives at a level, the live number must not be the
        // one that gets covered.
        for (painter, span) in self.mark_painters(frame, scales) {
            let (chart_rect, gutter) = (
                frame.areas.side_rect(span.side),
                frame.areas.side_gutter(span.side),
            );
            // A line measured on the trail ends at its gutter: the tape needs its own.
            let own = gutter != frame.areas.side_gutter(self.axis_side());
            let other = (own || span.scale != frame.scale)
                .then(|| self.last_price(frame, &span.scale, (chart_rect, gutter), chrome))
                .flatten();
            let same = self
                .frame
                .last_price
                .as_ref()
                .filter(|_| span.scale == frame.scale);
            let last = other.as_ref().or(same);
            crate::pane::render_registry::AxisMarksPass {
                painter: &painter,
                chart_rect,
                axis_x: gutter.left(),
                scale: &span.scale,
                levels: if span.tags_here { levels } else { &[] },
                last,
                covered,
            }
            .paint(self.layer_renderers);
        }
        // The candles' own marks, so they are placed and clipped in their
        // pane: where venue candles give way to bars built from prints, and
        // where backfilled prints give way to live ones.
        let divider = |gaps| DividerPass {
            painter,
            pane: history_rect,
            total,
            candle_width: cw,
            viewport: &frame.view,
            seam: self.seam_slot(),
            boundary: self.series.state.backfill_boundary(),
            bars: self.series.state.bars(),
            gaps,
        };
        if self.layer_visible(ChartLayer::SeamDivider, chrome.style) {
            self.layer_renderers.seam(&mut divider(&[]));
        }
        if self.layer_visible(ChartLayer::BackfillDivider, chrome.style) {
            self.layer_renderers.backfill(&mut divider(&[]));
        }
        // Under the venue seam's switch: both mark the provenance of the bars
        // either side of a line.
        if self.layer_visible(ChartLayer::SeamDivider, chrome.style) {
            self.layer_renderers
                .feed_gaps(&mut divider(chrome.feed_gaps));
        }
        self.time_strip(frame, chrome, time_chip, book)
            .paint(time_marks);
    }

    /// `TabPaper::label_takes_pointer_price`, where the pointer feeds the paper input.
    fn label_takes_price(
        &self,
        chart: egui::Rect,
        scale: &PriceScale,
        chrome: &PaneChrome<'_>,
    ) -> bool {
        let candles = crate::bands::drawing_area(chart, self.frame.candles_right);
        let tags = order_tag_band(flow_rect(candles), flow_rect(chart), Some(scale));
        let feeds = chrome.paper_takes_input && chrome.toolrail.tool().drawing_tool().is_none();
        let hand = self.hover_pos.filter(|_| feeds);
        hand.is_some_and(|at| (chrome.paper).label_takes_pointer_price([at.x, at.y], tags, scale))
    }
    /// The last marks on the canvas: the jump-to-live chip, the empty-view
    /// notice, the crosshair, the pointer compass and the status badge, in that
    /// order so each sits on top of the ones before it.
    pub(super) fn paint_canvas_chrome(
        &self,
        frame: &DrawFrame<'_>,
        (pointed, axis_x): (egui::Rect, f32),
        nothing_in_view: bool,
        (pointer_scale, compass): (&PriceScale, Option<&PointerCompass>),
        chrome: &PaneChrome<'_>,
    ) {
        let palette = theme::get(frame.painter.ctx());
        let &DrawFrame {
            painter,
            areas,
            history_rect,
            ..
        } = frame;
        // The way back from history (audit F6), painted over the strip's
        // labels on the same geometry the input path registered.
        let tape_chip = super::lane_rail::tape_live_chip(self);
        for chip in self.shown_live_chip().into_iter().chain(tape_chip) {
            draw_live_chip(painter, chip);
        }
        // Panned off the data (or a rebuild re-cut the series under the
        // window): the chart is whole — axis, tape, badges — but there is
        // nothing in the candles' pane, so say so and say the way back.
        if nothing_in_view {
            let notice = quantick_chart::pane_scene::empty_view_prim(flow_rect(history_rect));
            crate::scene_painter::paint(painter, egui::Pos2::ZERO, &[notice], &palette);
        }
        if self.layer_visible(ChartLayer::Crosshair, chrome.style) {
            self.layer_renderers
                .crosshair(&mut crate::pane::render_registry::CrosshairPass {
                    painter,
                    chart_rect: pointed,
                    axis_x,
                    scale: pointer_scale,
                    pointer: self.hover_pos.map(pos),
                    armed: chrome.toolrail.tool() == Tool::Crosshair,
                    priced: !self.label_takes_price(pointed, pointer_scale, chrome),
                });
        }
        // Last of the canvas marks: what the pointer asks for is on top.
        // Decided in `axis_claims`, where the axes read it too.
        if let Some(compass) = compass.as_ref() {
            self.layer_renderers
                .pointer(&mut crate::pane::render_registry::PointerPass {
                    painter,
                    compass,
                    axis_x,
                    time_strip: self.frame.time_text(flow_rect(
                        split_time_strip(areas.time_strip, self.frame.lane_divider_x).0,
                    )),
                    tz: chrome.tz,
                });
        }
    }
}
