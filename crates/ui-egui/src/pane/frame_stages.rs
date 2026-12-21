//! The writing stages of [`ChartPane::draw_chart`](super::ChartPane::draw_chart)
//! that need a field of the pane mutably while the frame's series stay
//! borrowed: the tape's layers ([`FlowFrame`]) and the candle pane's
//! ([`HistoryStage`]).
//!
//! Each is an owner type holding the per-frame context its passes share —
//! geometry, painter, viewport, the resolved dress — built once by the
//! orchestrator, and each method takes only the one field it writes. That is
//! what lets them run under the frame's borrows of `self.state`: a `&mut self`
//! method could not, and a free function handed every input separately would
//! take a dozen of them.

use quantick_ui_model::pane::FLOW_PENDING_REPAINT;
use std::sync::Arc;

use crate::indicators::{COLLAPSED_CHEVRON, EXPANDED_CHEVRON};
use crate::scene_painter::{flow_rect, premultiplied};
use eframe::egui;
use quantick_chart::flow_geometry::{FlowWindow, FlowWindowInputs};
use quantick_chart::flow_scene::legend::legend_tick_regions;
use quantick_chart::indicator_scene::{LaneWindow, PaneFrame, PlotX};
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::frame_stages::{FrameStage, StageMarks as _};
use quantick_orderflow::reserved_span_ms;
use quantick_shell_runtime::metrics::StageClock;

use crate::drawings::Drawings;
use crate::orderflow_view::{LiveLane, OrderflowView, VisibleBarTimeline};
use crate::style::CandleStyle;
use crate::viewport::Viewport;
use quantick_chart::footprint_scene::{LayerFrame, Sink};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_stores::footprint_presentation::{CandleStyles, LadderSlots};

use super::PaneChrome;
use super::PaneFootprint;
use super::draw_frame::DrawFrame;
use super::frame_layout::{CandleDress, FrameStart};
use super::render_registry::{
    CandlePass, FlowPass, FootprintPass, IndicatorPanePass, LegendPass, OverlayPass,
    RenderRegistry, StripPass,
};

/// Whether `QUANTICK_FOOTPRINT_DEBUG=1` asks the footprint legend for its own
/// inputs (scenario harness only; a shipping build never does).
fn footprint_debug() -> bool {
    #[cfg(any(feature = "scenario-harness", test))]
    {
        static DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *DEBUG.get_or_init(|| {
            quantick_feed::hooks::captured::var("QUANTICK_FOOTPRINT_DEBUG")
                .is_some_and(|value| value == "1")
        })
    }
    #[cfg(not(any(feature = "scenario-harness", test)))]
    false
}

/// The FRVP fold budget the process was launched with, read once so a fold
/// never touches the environment on a frame. `QUANTICK_FRVP_FOLD_BUDGET` is a
/// capture hook (scenario harness or test only): at one bar a fold advances
/// one bar per frame, holding the filling profile on screen for a capture.
pub(super) fn fold_budget() -> usize {
    static BUDGET: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        #[cfg(any(feature = "scenario-harness", test))]
        let explicit = quantick_feed::hooks::captured::var("QUANTICK_FRVP_FOLD_BUDGET");
        #[cfg(not(any(feature = "scenario-harness", test)))]
        let explicit: Option<String> = None;
        quantick_drawings::frvp::fold_budget(explicit.as_deref())
    })
}

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks!["QUANTICK_FOOTPRINT_DEBUG", "QUANTICK_FRVP_FOLD_BUDGET"];

/// The tape's share of one frame: the geometry every flow pass reads and the
/// projection this frame got back from the book worker.
///
/// It holds no borrow of the tape itself — each pass is handed the
/// `OrderflowView` it paints — so the pane stays readable between them.
pub(super) struct FlowFrame<'a> {
    renderers: &'static RenderRegistry,
    painter: &'a egui::Painter,
    rect: egui::Rect,
    /// The candles' own pane: the one right edge candles and flow layers share.
    history: egui::Rect,
    viewport: &'a Viewport,
    total: usize,
    prefix_len: usize,
    background: egui::Color32,
    lane_width: f32,
    inverted: bool,
    price_range: (f64, f64),
    tick_chart: bool,
    projection: Option<Arc<VisibleOrderflow>>,
    regional: Option<(
        Arc<quantick_orderflow::projection::flow_tape::FlowTapeFrame>,
        Arc<super::flow_drawing::FlowDrawing>,
    )>,
}

impl<'a> FlowFrame<'a> {
    pub(super) fn new(
        renderers: &'static RenderRegistry,
        frame: &DrawFrame<'a>,
        lane_width: f32,
        viewport: &'a Viewport,
        inverted: bool,
    ) -> Self {
        Self {
            renderers,
            painter: frame.painter,
            rect: frame.chart_rect,
            history: frame.history_rect,
            viewport,
            total: frame.total,
            prefix_len: frame.prefix.len(),
            background: frame.canvas_background,
            lane_width,
            inverted,
            price_range: frame.scale.range(),
            tick_chart: false,
            projection: None,
            regional: None,
        }
    }

    /// Ask the book worker to project the visible bars and keep the newest
    /// frame it has built, over the window [`FlowWindow`] decides.
    ///
    /// `demand` says whether anything but the depth map and the bubbles
    /// consumes the projection: the live strip draws the same clusters, and
    /// the lane's marks need the frame's live edge. Stated every frame, so
    /// with the bubbles hidden the pipeline stays alive for the strip, and
    /// with every other flow layer off the lane is still marked instead of
    /// being a reserved but empty band whose menu entry claims it is on.
    pub(super) fn project(
        &mut self,
        orderflow: Option<&mut OrderflowView>,
        demand: bool,
        state: &crate::state::ChartState,
        frame: &DrawFrame<'_>,
    ) {
        let window = FlowWindow::new(FlowWindowInputs {
            viewport: self.viewport,
            total: self.total,
            prefix_len: self.prefix_len,
            start: frame.start,
            end: frame.end,
            closed_total: frame.closed_total,
            chart: flow_rect(self.rect),
            history: flow_rect(self.history),
            lane_width_px: self.lane_width,
        });
        let series = (frame.prefix, frame.closed, frame.partial);
        let timeline = VisibleBarTimeline::of_window(state.timeline_revision(), &window, series);
        self.tick_chart = state.tick_membership().is_some();
        self.projection = orderflow.and_then(|orderflow| {
            let mut clock = StageClock::start();
            orderflow.project_flow_executions(
                state,
                window.slots.clone(),
                window.pixels,
                self.price_range,
                window.clip,
            );
            clock.ended(FrameStage::FlowExecutions, None);
            if orderflow.flow_execution_progress().pending {
                self.painter
                    .ctx()
                    .request_repaint_after(FLOW_PENDING_REPAINT);
            }
            orderflow.set_slice_marks(window.trail_strip_px, self.prefix_len);
            orderflow.set_projection_demand(demand);
            let window_ms = orderflow.live_lane_window_ms(frame.closed);
            let ctx = self.painter.ctx();
            orderflow.note_tape_gesture(tape_gesture(ctx));
            // The tape's automatic window comes from the newest bars of the
            // series, never from the slice on screen: panning the candles is
            // not a statement about how much market time the tape shows.
            let projected = orderflow.project_visible(
                timeline,
                window.lane,
                window.on_newest_bar,
                Some(reserved_span_ms(frame.closed)),
                frame.scale.range(),
                Some(window.pane_geometry(frame.closed, frame.partial, window_ms)),
                &mut clock,
            );
            orderflow.record_stages(clock.laps());
            if orderflow.tape_moving() {
                // The frame after a move is the one that finds the tape still.
                ctx.request_repaint_after(TAPE_STILL_REPAINT);
            }
            projected
        });
    }

    /// Whether this frame has a projection to paint.
    pub(super) fn projected(&self) -> bool {
        self.projection.is_some()
    }

    /// The oldest slot the depth map covers, asked only when `wanted` says a
    /// range profile is there to cut its paint at it.
    pub(super) fn first_heat_slot(&self, wanted: impl FnOnce() -> bool) -> Option<usize> {
        self.projection
            .as_ref()
            .filter(|_| wanted())
            .and_then(|frame| frame.first_heat_slot())
    }

    fn pass<'s>(
        &'s self,
        owner: &'s OrderflowView,
        projection: &'s VisibleOrderflow,
    ) -> FlowPass<'s> {
        FlowPass {
            owner,
            painter: self.painter,
            rect: self.rect,
            viewport: self.viewport,
            total: self.total,
            projection,
            background: self.background,
            lane_width: self.lane_width,
            inverted: self.inverted,
            price_range: self.price_range,
            tick_chart: self.tick_chart,
        }
    }

    /// Resting liquidity: the bottom visual layer.
    pub(super) fn heatmap(&self, owner: Option<&OrderflowView>) {
        if let Some(owner) = owner {
            if let Some(projection) = self.projection.as_deref() {
                self.renderers.heatmap(&mut self.pass(owner, projection));
            } else {
                owner.draw_lane_boundary(self.painter, self.rect, self.lane_width, self.background);
            }
        }
    }

    fn execution_geometry(&self) -> Option<quantick_chart::flow_execution::FlowExecutionGeometry> {
        let h = self.history;
        quantick_chart::flow_execution::FlowExecutionGeometry::new(
            *self.viewport,
            self.total,
            self.prefix_len,
            self.price_range,
            [h.left(), h.top(), h.right(), h.bottom()],
            self.inverted,
        )
    }

    /// Quiet context sits below footprint; one cached plan serves both paint passes.
    pub(super) fn regional_context(
        &mut self,
        owner: Option<&OrderflowView>,
        backing: Option<egui::Color32>,
    ) {
        if let Some(owner) = owner
            && let Some(frame) = owner.flow_execution_handle()
            && let Some(geometry) = self.execution_geometry()
        {
            let drawing = super::flow_drawing::cached_flow(
                self.painter,
                self.history,
                frame,
                geometry.with_display_scale(owner.cached_config().bubbles.display_scale.candle),
                self.background,
                backing,
                owner.cached_config().tick_look(),
            );
            drawing.paint(self.painter, false);
            owner.note_flow_paint(frame, drawing.viewport_frame.as_ref());
            self.regional = Some((
                Arc::clone(drawing.viewport_frame.as_ref().unwrap_or(frame)),
                drawing,
            ));
        }
    }

    pub(super) fn regional_aggressions(&self) {
        if let Some((_, drawing)) = &self.regional {
            drawing.paint(self.painter, true);
        }
    }

    /// Earned inner circumferences and labels finish the regional bubbles.
    pub(super) fn regional_perimeters(&self) {
        if let Some((frame, drawing)) = &self.regional {
            super::flow_drawing::draw_flow_perimeters(
                self.painter,
                self.history,
                frame,
                &drawing.plan,
            );
            drawing.paint_labels(self.painter);
        }
    }

    /// Native Tape and ordinary aggressions retain their original foreground order.
    pub(super) fn aggressions(&self, owner: Option<&OrderflowView>) {
        if let Some(owner) = owner
            && let Some(projection) = self.projection.as_deref()
        {
            self.renderers
                .aggressions(&mut self.pass(owner, projection));
        }
    }

    /// The canvas's key, in a pass of its own so the bubble switch cannot
    /// take it down with them. Returns where it landed, for the chrome.
    pub(super) fn legend(
        &self,
        owner: Option<&OrderflowView>,
        legend_inset: f32,
    ) -> Option<egui::Rect> {
        let mut bounds = None;
        let tick_regions = owner.and_then(|owner| {
            legend_tick_regions(
                owner.flow_execution_replaces_history(),
                owner.cached_config().volume_dots.tick_bubbles.is_some(),
                self.regional.as_ref().map(|(_, drawing)| &drawing.plan),
            )
        });
        if let Some(owner) = owner
            && let Some(projection) = self.projection.as_deref()
        {
            self.renderers.legend(&mut LegendPass {
                owner,
                painter: self.painter,
                rect: self.rect,
                projection,
                background: self.background,
                lane_width: self.lane_width,
                legend_inset,
                tick_regions,
                bounds: &mut bounds,
            });
        }
        bounds
    }

    /// The live strip: the book right now plus the forming bar's aggression
    /// histogram, beside the axis the price labels live on. Its own rect, so
    /// chart layers never bleed into it. The histogram follows `partial`
    /// (not its visible filter): the strip reports the bar forming now even
    /// while the user pans through history.
    pub(super) fn strip(
        &self,
        owner: Option<&mut OrderflowView>,
        frame: &DrawFrame<'_>,
        forming: Option<&quantick_engine::BarFootprint>,
    ) {
        if let Some(owner) = owner
            && let Some(strip) = frame.areas.live_strip
        {
            self.renderers.strip(&mut StripPass {
                owner,
                painter: self.painter,
                rect: strip,
                scale: &frame.scale,
                background: self.background,
                partial_time: frame.partial.map(|bar| bar.open_time),
                forming,
            });
        }
    }
}

/// Bring the drawings' cached folds up to date before anything paints over
/// the depth map: the range profiles (`quantick_drawings::frvp`) and the anchored VWAPs
/// (`quantick_drawings::avwap`), both from the same series.
///
/// Key-guarded inside: the common frame compares one small key per object
/// and folds nothing. It runs after the heatmap projection on purpose — the
/// map's left boundary is where each profile's paint cuts from fill to
/// silhouette, and the O(cells) scan behind it is paid only while a profile
/// object exists.
pub(super) fn refresh_drawing_folds(
    drawings: &mut Drawings,
    inputs: &quantick_drawings::frvp::RefreshInputs<'_>,
    ctx: &egui::Context,
) {
    if quantick_drawings::frvp::refresh(drawings, inputs) {
        // A range too long for one pass: paint what is folded and come
        // straight back for the next slice. Without this the fill would
        // stall wherever the tape happened to stop waking the window.
        ctx.request_repaint();
    }
    // The anchored-VWAP objects' cached rows, same pass discipline: a key
    // comparison per object on the common frame, a replay only when the
    // tape or the config moved.
    quantick_drawings::avwap::refresh(
        drawings,
        &quantick_drawings::avwap::RefreshInputs {
            state: inputs.state,
            prefix: inputs.prefix,
        },
    );
}

/// The frame's [`LaneWindow`], resolved only when a lane is drawn and a tape
/// is there to ask for its window.
#[derive(Clone, Copy)]
pub(super) struct PaneLane(LaneWindow);

impl PaneLane {
    pub(super) fn resolve(
        divider: Option<f32>,
        live_lane: Option<LiveLane>,
        orderflow: Option<&OrderflowView>,
        frame: &DrawFrame<'_>,
    ) -> Option<Self> {
        let (divider, lane) = divider.zip(live_lane)?;
        let window = orderflow?.live_lane_window_ms(frame.visible_state);
        Some(Self(LaneWindow::new(divider, lane.end_ms, window)))
    }
}

/// The candle pane's share of one frame: the clipped painter, the viewport
/// and the candles' dress, for the passes that paint the bars themselves and
/// what rides on them.
pub(super) struct HistoryStage<'a, 'f> {
    pub(super) renderers: &'static RenderRegistry,
    pub(super) frame: &'a DrawFrame<'f>,
    /// Clipped to the candles' own pane: panning far enough into history
    /// sends the newest bars off the right of it, and they scroll out of
    /// sight behind the tape instead of being drawn over it.
    pub(super) clip: egui::Painter,
    pub(super) viewport: &'a Viewport,
    pub(super) dress: CandleDress,
}

impl<'a, 'f> HistoryStage<'a, 'f> {
    /// The candle pass, for both of its stages (the clear under the depth
    /// map and the candles themselves).
    pub(super) fn candle_pass<'s>(
        &'s self,
        indicators: &'s IndicatorViews,
        clear_depth: bool,
        base: &'s CandleStyle,
        ladders: LadderSlots<'s>,
    ) -> CandlePass<'s, 'f> {
        CandlePass {
            frame: self.frame,
            painter: &self.clip,
            viewport: self.viewport,
            indicators,
            clear_depth,
            half: self.dress.half,
            candle_lane: self.dress.candle_lane,
            content_half: self.dress.content_half,
            styles: CandleStyles::new(base, self.dress.faded.as_ref(), ladders),
            pixel: None,
        }
    }

    fn plot_x(&self) -> PlotX<'a> {
        PlotX {
            viewport: self.viewport,
            right: self.frame.right,
            total: self.frame.total,
        }
    }

    /// The footprint rides directly on the candles, before everything drawn
    /// over them: it is a representation of the bars themselves, not an
    /// annotation. Prefix (venue) candles carry no tape and draw no ladder —
    /// the layer starts where trade-built bars start.
    pub(super) fn footprint(
        &self,
        footprint: &mut PaneFootprint,
        state: &crate::state::ChartState,
        chrome: &PaneChrome<'_>,
        depth_visible: bool,
        start: &FrameStart,
    ) {
        let frame = self.frame;
        let (viewport, right, total) = (self.viewport, frame.right, frame.total);
        // The forming bar's ladder is the ~10 Hz snapshot taken with the
        // accumulation switch at the top of the frame, shared with the
        // range-profile drawings.
        let palette = crate::theme::get(frame.painter.ctx());
        let measure = crate::scene_painter::FontMeasure(frame.painter.ctx(), &palette);
        let history = frame.history_rect;
        let layer = LayerFrame {
            chart_rect: flow_rect(history),
            scale: &frame.scale,
            footprints: state.bar_footprints(),
            first_state_slot: frame.prefix.len(),
            visible: (frame.start, frame.end),
            // Field access, not `live_ladder`: the draw below needs the
            // level of detail mutably while this borrow is alive.
            partial: footprint
                .live
                .as_ref()
                .map(|(_, _, ladder)| ladder)
                .filter(|_| frame.partial_visible.is_some()),
            partial_slot: frame.closed_total,
            x_center: &|slot| viewport.x_center(slot, right, total),
            // The *content* half-width, which is not always the candle's.
            // A style that draws inside the candle is bounded by it; one
            // that draws in a box beside it is bounded only by the slot,
            // and charging it the candle gap as well spends a quarter of
            // the row on air twice over.
            half: self.dress.content_half,
            candle_width: frame.cw,
            side_inferred: chrome.side_inferred,
            depth_visible,
            pixels_per_point: frame.painter.ctx().pixels_per_point(),
            // Field access, not `ChartPane::footprint_config`: the method
            // borrows the whole pane and the draw below needs the level of
            // detail mutably. Same resolution rule.
            config: footprint.config.resolve(chrome.footprint),
            heat: &palette.resolved.footprint_heat,
            text: palette.footprint_text,
            measure: &measure,
            debug: footprint_debug(),
            sink: Sink::default(),
        };
        self.renderers.footprint(&mut FootprintPass {
            frame: &layer,
            painter: &self.clip,
            palette: &palette,
            lod: &mut footprint.lod,
            footprint_visible: start.footprint_paints,
            candle_aggression: start.candle_aggression,
            native_grid: state
                .tape_price_step()
                .zip(state.tape_reference_price())
                .map(
                    |(step, reference_price)| quantick_orderflow::projection::CandleDotGrid {
                        step,
                        reference_price,
                    },
                ),
            current_partial: state.partial_footprint(),
        });
    }

    /// Overlay indicator plots ride the candles' own clip, scale and
    /// x-mapping — after candles, before aggression bubbles (the same
    /// paint-order slot draw objects take).
    pub(super) fn overlay(&self, indicators: &IndicatorViews) {
        self.renderers.overlay(&mut OverlayPass {
            frame: self.frame,
            painter: &self.clip,
            plot_x: &self.plot_x(),
            indicators,
        });
    }

    /// Pane indicators stack in the band carved off the chart, sharing the
    /// candles' x-mapping so bars and their flow read as one chart. Each
    /// pane records the range it auto-fitted to, so the gesture over its
    /// axis zooms the very range this frame drew.
    pub(super) fn indicator_panes(
        &self,
        indicators: &mut IndicatorViews,
        lane: Option<PaneLane>,
        guide_x: Option<f32>,
        grid: egui::Color32,
    ) {
        let frame = self.frame;
        let plot_x = self.plot_x();
        let lane_steps = lane.map_or_else(Vec::new, |lane| {
            lane.0.steps(frame.closed, frame.prefix.len())
        });
        for ((view, pane), gutter) in indicators
            .visible_panes_mut()
            .zip(&frame.areas.indicator_panes)
            .zip(&frame.areas.pane_gutters)
        {
            let pane_rect = egui::Rect::from_min_max(
                egui::pos2(frame.history_rect.left(), pane.rect.top()),
                egui::pos2(frame.history_rect.right(), pane.rect.bottom()),
            );
            let pane_frame = PaneFrame {
                rect: flow_rect(pane_rect),
                lane: lane.map(|lane| {
                    lane.0.frame(
                        pane.rect.top(),
                        pane.rect.bottom(),
                        frame.chart_rect.right(),
                        &lane_steps,
                    )
                }),
                gutter: flow_rect(*gutter),
                background: premultiplied(frame.canvas_background),
                grid: premultiplied(grid),
                collapsed: pane.collapsed,
                chevron: if pane.collapsed {
                    COLLAPSED_CHEVRON
                } else {
                    EXPANDED_CHEVRON
                },
            };
            self.renderers.indicator_pane(&mut IndicatorPanePass {
                painter: frame.painter,
                frame: &pane_frame,
                view,
                plot_x: &plot_x,
                start: frame.start,
                end: frame.end,
                partial_slot: frame.partial_visible.map(|_| frame.closed_total),
            });
            if view.mouse_vertical_line
                && !pane.collapsed
                && let Some(x) = guide_x
            {
                crate::indicator_guide::paint(frame.painter, pane_rect, x);
            }
        }
    }
}

/// How soon a held tape that moved is painted again, to find it still.
const TAPE_STILL_REPAINT: std::time::Duration = std::time::Duration::from_millis(50);

/// How long after a wheel turn the tape still counts as moving.
const TAPE_WHEEL_GESTURE_S: f64 = 0.12;

/// A pointer is down, or a wheel turned within [`TAPE_WHEEL_GESTURE_S`].
fn tape_gesture(ctx: &egui::Context) -> bool {
    let id = egui::Id::unique("orderflow_tape_wheel_at");
    let (now, wheel, down) = ctx.input(|input| {
        let wheel = crate::widgets::raw_scroll_delta(input) != egui::Vec2::ZERO;
        (input.time, wheel, input.pointer.any_down())
    });
    if wheel {
        ctx.data_mut(|data| data.insert_temp(id, now));
    }
    let last = ctx.data(|data| data.get_temp::<f64>(id));
    down || last.is_some_and(|at| now - at < TAPE_WHEEL_GESTURE_S)
}
