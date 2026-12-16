//! A chart pane serves its own tape calls: the size rule's facts from its
//! bars and its view, the gain and opening scale its view keeps, and its view
//! as the config door the fold and view calls write through.
use super::ChartPane;
use quantick_control::error::ControlError;
use quantick_control_handlers::bubble_scale::{BubbleScalePane, BubbleScalePort};
use quantick_control_handlers::flow_door::{FlowConfigPane, no_view};
use quantick_control_handlers::opening_scale::OpeningScalePort;
use quantick_control_handlers::wire::{
    bubble_scale::BubbleScaleTarget, opening_scale::OpeningScaleTarget,
};
use quantick_feed::worker_threads::OsThreads;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use quantick_session::pane_flow::OrderflowPane;
/// The pane's order-flow view, or the refusal.
fn tape(pane: &mut ChartPane) -> Result<&mut OrderflowPane<OsThreads>, ControlError> {
    pane.orderflow.as_deref_mut().ok_or_else(no_view)
}
impl BubbleScalePort for ChartPane {
    fn bubble_scale_pane(&self) -> Result<BubbleScalePane, ControlError> {
        self.bubble_scale_facts().ok_or_else(no_view)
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
impl FlowConfigPane for ChartPane {
    fn flow_door(&mut self) -> Option<&mut dyn ConfigDoor> {
        Some(self.orderflow.as_mut()?)
    }
}
impl OpeningScalePort for ChartPane {
    fn tick_flow_active(&self) -> Result<bool, ControlError> {
        let tick_chart = self.bubble_scale_pane()?.tick_chart;
        let flow = self
            .orderflow
            .as_ref()
            .is_some_and(|view| view.flow_execution_active());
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
