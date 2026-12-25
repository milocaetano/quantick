//! The control plane's trait doors on any pane that reaches session's
//! [`PaneCore`]: the analysis, marks, bubble and tape calls read and write the
//! core alone; the axis and annotate calls add what the tab's pane measured
//! on its last frame, through [`TabPane`]'s hooks. The order-flow view's own
//! doors are [`crate::flow_pane_doors`]'s.
//!
//! [`PaneCore`]: quantick_session::pane_core::PaneCore
use std::ops::DerefMut;

use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart_interaction::viewport::TRIPLE_CLICK_ZOOM;
use quantick_control::error::ControlError;
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_control_wire::chart::ViewportSnapshot;
use quantick_control_wire::opening_scale::OpeningScaleTarget;
use quantick_drawings::{ChartPoint, DrawingBand, DrawingTool, Drawings};
use quantick_engine::bar_registry::BarConfiguration;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use quantick_session::pane_flow::OrderflowPane;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::pane_stack::{StackPane, TabPane};

use crate::analysis::AnalysisPane;
use crate::annotate::AnnotatedPane;
use crate::axis_pane::{AxisPane, NativeTape};
use crate::bubble_pane::{AssetSave, BubbleLook, BubblePane, TickSpherePane};
use crate::bubble_scale::{BubbleScalePane, BubbleScalePort};
use crate::flow_door::{FlowConfigPane, no_view};
use crate::opening_scale::OpeningScalePort;
use crate::pane_marks::PaneMarks;

type Theme = quantick_appearance::orderflow::OrderflowAppearance;

/// The pane's order-flow view, or the refusal.
fn tape<P>(pane: &mut P) -> Result<&mut OrderflowPane<P::Threads>, ControlError>
where
    P: StackPane<Flow: DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    pane.core_mut().orderflow.as_deref_mut().ok_or_else(no_view)
}

impl<P: StackPane> AnalysisPane for P {
    fn pane_id(&self) -> u64 {
        self.core().id
    }
    fn indicators(&self) -> &IndicatorViews {
        &self.core().indicators
    }
    fn drawings(&self) -> &Drawings<DrawingTool> {
        &self.core().drawings
    }
}

impl<P: StackPane> PaneMarks for P {
    fn marks(&mut self) -> &mut Drawings<DrawingTool> {
        &mut self.core_mut().drawings
    }
    fn marks_bars(&self) -> BarConfiguration {
        let core = self.core();
        core.layout
            .drawings_spec
            .unwrap_or(*core.series.state.spec())
    }
    fn restamp_mark(&mut self, index: usize) {
        self.core_mut().shared_marks_mut().restamp(index);
    }
}

impl<P> BubblePane for P
where
    P: StackPane<Flow: DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    type Theme = Theme;
    fn tick_sphere_pane(&self) -> TickSpherePane {
        let core = self.core();
        let asset = core.orderflow.as_ref().and_then(|owner| owner.asset());
        let asset_mode = asset.is_some_and(|asset| asset.mode().is_some());
        TickSpherePane::new(core.series.state.tick_membership().is_some(), asset_mode)
    }
    fn bubble_look(&mut self) -> Option<&mut dyn BubbleLook<Theme>> {
        Some(self.core_mut().orderflow.as_deref_mut()?)
    }
    fn asset_save(&mut self) -> Option<&mut dyn AssetSave> {
        Some(self.core_mut().orderflow.as_deref_mut()?)
    }
}

impl<P> BubbleScalePort for P
where
    P: StackPane<Flow: DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    /// What the bubble size rule reads about this pane, the facts its size
    /// sliders and `orderflow.bubbles.size.set` both judge.
    fn bubble_scale_pane(&self) -> Result<BubbleScalePane, ControlError> {
        let core = self.core();
        let config = core.orderflow.as_ref().ok_or_else(no_view)?.cached_config();
        let tick_chart = core.series.state.tick_membership().is_some();
        Ok(BubbleScalePane::of(config, tick_chart))
    }
    fn set_bubble_scale(
        &mut self,
        target: BubbleScaleTarget,
        scale: f32,
    ) -> Result<(bool, f32), ControlError> {
        let (view, target) = (tape(self)?, target.into());
        let set =
            |config: &mut HeatmapConfig| _ = config.bubbles.display_scale.try_set(target, scale);
        Ok((view.edit_config(set), view.bubble_display_scale(target)))
    }
}

impl<P> FlowConfigPane for P
where
    P: StackPane<Flow: DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    fn flow_door(&mut self) -> Option<&mut dyn ConfigDoor> {
        Some(self.core_mut().orderflow.as_deref_mut()?)
    }
}

impl<P> OpeningScalePort for P
where
    P: StackPane<Flow: DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    fn tick_flow_active(&self) -> Result<bool, ControlError> {
        let tick_chart = self.bubble_scale_pane()?.tick_chart;
        let flow =
            (self.core().orderflow.as_ref()).is_some_and(|view| view.flow_execution_active());
        Ok(tick_chart && flow)
    }
    fn set_opening_scale(
        &mut self,
        target: OpeningScaleTarget,
        ignore: bool,
    ) -> Result<bool, ControlError> {
        let view = tape(self)?;
        let set =
            |config: &mut HeatmapConfig| config.volume_dots.ignore_opening_burst_in_scale = ignore;
        Ok(match target {
            OpeningScaleTarget::Candle => view.set_ignore_flow_opening(ignore),
            OpeningScaleTarget::Tape => view.edit_config(set),
        })
    }
}

impl<P> AxisPane for P
where
    P: TabPane<Flow: FlowLayers + DerefMut<Target = OrderflowPane<P::Threads>>>,
{
    fn frame_price_range(&mut self, low: f64, high: f64) {
        self.sync_price_axis_mode();
        let core = self.core_mut();
        let side = core.axis_side();
        core.price_view_mut(side).set_manual_range(low, high);
    }
    fn fit_prices(&mut self) {
        self.sync_price_axis_mode();
        let core = self.core_mut();
        let side = core.axis_side();
        core.price_view_mut(side).reset();
    }
    fn reset_time_strip(&mut self, tape: bool) -> bool {
        self.reset_time_axis(tape)
    }
    fn show_live_overview(&mut self) -> bool {
        self.core_mut().model.live_overview()
    }
    /// Back to live with the last price centred, as the canvas's double and
    /// triple click do on the candles or on the `tape`; `false`, and nothing
    /// moves, when the pane does not show that side.
    fn centre_live(&mut self, tape: bool, zoom_in: bool) -> bool {
        let core = self.core_mut();
        if !tape {
            return !core.tape_modes().0 && core.model.live_centre(zoom_in);
        }
        let lane = core.orderflow.as_deref_mut();
        let Some(lane) = lane.filter(|lane| lane.cached_config().lane_enabled()) else {
            return false;
        };
        lane.set_tape_end(TapeEnd::Live);
        if zoom_in {
            lane.zoom_live_lane(TRIPLE_CLICK_ZOOM);
        }
        core.model.live_centre = true;
        true
    }
    fn framing(&self) -> ViewportSnapshot {
        crate::chart::tab_pane::viewport_snapshot(self)
    }
    fn native_tape(&mut self) -> Option<&mut dyn NativeTape> {
        let tape = self.core_mut().orderflow.as_deref_mut();
        Some(tape.filter(|tape| tape.cached_config().native_tape())?)
    }
}

impl<P: TabPane> AnnotatedPane for P {
    fn drawing_scope_ready(&self) -> bool {
        self.core().layout.drawing_scope_ready()
    }
    fn pane_id(&self) -> u64 {
        self.core().id
    }
    fn layout_id(&self) -> Option<u64> {
        self.core().layout_id().map(|id| id.0)
    }
    fn pagination_revision(&self) -> u64 {
        self.core().pagination_revision()
    }
    fn slots(&self) -> usize {
        self.core().slots()
    }
    fn slot_at_time(&self, time_ms: i64) -> Option<usize> {
        self.core().slot_at_time(time_ms)
    }
    fn slot_open_time(&self, slot: usize) -> Option<i64> {
        self.core().slot_open_time(slot)
    }
    fn anchor_time(&self, bar: f32) -> Option<i64> {
        self.core().series_read().anchor_time(bar)
    }
    fn stamp(&self, point: &mut ChartPoint) {
        self.core().series_read().stamp(point);
    }
    fn drawings(&self) -> &Drawings<DrawingTool> {
        &self.core().drawings
    }
    fn drawings_mut(&mut self) -> &mut Drawings<DrawingTool> {
        let core = self.core_mut();
        (core.drawings).set_text_spacing(core.model.viewport.px_per_bar());
        &mut core.drawings
    }
    /// The tab sweeps what rode a removed drawing on this same frame
    /// (`quantick_session::tab::Tab::apply_strategy_cleanup`); a pane holds none.
    fn sweep_orphans(&mut self) {}
    /// The last carve's collapse, else the shared rule.
    fn band_refusal(&self, band: &DrawingBand) -> Option<&'static str> {
        let views = &self.core().indicators;
        (self.carved_band_refusal(band))
            .or_else(|| quantick_drawings::gesture::band_refusal(views, &[], band))
    }
}

#[cfg(test)]
#[path = "pane_doors_tests.rs"]
mod tests;
