//! The order-flow view as the layer policy's config door: every switch is
//! written by [`quantick_chart::orderflow_layers`] and committed here. It is
//! also the pane menus' and header's door, [`PaneMenuFlow`].
use super::OrderflowView as V;
pub(crate) use quantick_chart::orderflow_layers::{
    bbo_lines_block, bbo_lines_drawn, native_tape_block,
};
use quantick_orderflow::{BubbleScaleTarget, ConfigDoor, HeatmapConfig, LaneView, LaneWindow};
use quantick_ui_model::pane_menu_apply::PaneMenuFlow;
impl ConfigDoor for V {
    fn config(&self) -> &HeatmapConfig {
        self.cached_config()
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        V::edit_config(self, edit)
    }
}
impl PaneMenuFlow for V {
    fn flow_execution_active(&self) -> bool {
        super::flow_execution::FlowExecutionView::active(&self.config)
    }
    fn ignore_flow_opening(&self) -> bool {
        self.flow_execution.ignore_opening()
    }
    fn set_ignore_flow_opening(&mut self, ignore: bool) -> bool {
        let changed = self.flow_execution.set_ignore_opening(ignore);
        if changed {
            self.look.note_edit();
        }
        changed
    }
    fn live_lane_window(&self) -> LaneWindow {
        self.config.live_lane.window
    }
    fn lane_window_setting(&self) -> LaneWindow {
        self.look.lane_window_setting()
    }
    fn set_live_lane_window(&mut self, window: LaneWindow) {
        self.navigate_live_lane_window(window);
        self.look.note_lane_set(&self.config);
    }
    fn set_lane_view(&mut self, view: LaneView) -> bool {
        self.edit_lane(|lane| lane.set_view(view))
    }
    fn set_bubble_display_scale(&mut self, target: BubbleScaleTarget, value: f32) -> bool {
        V::edit_config(self, |c| _ = c.bubbles.display_scale.try_set(target, value))
    }
    fn settings_panel_mut(&mut self) -> &mut quantick_workspace::orderflow_panel::OrderFlowPanel {
        &mut self.settings_panel
    }
}
#[cfg(test)]
impl V {
    /// Move `switch` as its toolbar or menu does.
    pub(crate) fn switch_layer(&mut self, switch: quantick_layers::OrderflowSwitch, on: bool) {
        use quantick_chart::orderflow_layers::write_switch;
        V::edit_config(self, |config| write_switch(config, switch, on));
    }
}
