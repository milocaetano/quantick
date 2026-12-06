//! The order-flow view as the layer policy's config door: every switch is
//! written by [`quantick_chart::orderflow_layers`] and committed here. It is
//! also the pane menus' and header's door, [`PaneMenuFlow`].
use super::OrderflowView as V;
pub(crate) use quantick_chart::orderflow_layers::{
    bbo_lines_block, bbo_lines_drawn, native_tape_block,
};
use quantick_orderflow::{BubbleScaleTarget, ConfigDoor, HeatmapConfig, LaneView, LaneWindow};
use quantick_ui_model::pane_menu_apply::PaneMenuFlow;
use quantick_workspace::orderflow_panel::OrderFlowPanel;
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
        V::flow_execution_active(self)
    }
    fn ignore_flow_opening(&self) -> bool {
        V::ignore_flow_opening(self)
    }
    fn set_ignore_flow_opening(&mut self, ignore: bool) -> bool {
        V::set_ignore_flow_opening(self, ignore)
    }
    fn live_lane_window(&self) -> LaneWindow {
        V::live_lane_window(self)
    }
    fn lane_window_setting(&self) -> LaneWindow {
        V::lane_window_setting(self)
    }
    fn set_live_lane_window(&mut self, window: LaneWindow) {
        V::set_live_lane_window(self, window);
    }
    fn set_lane_view(&mut self, view: LaneView) -> bool {
        V::set_lane_view(self, view)
    }
    fn set_bubble_display_scale(&mut self, target: BubbleScaleTarget, value: f32) -> bool {
        V::set_bubble_display_scale(self, target, value)
    }
    fn settings_panel_mut(&mut self) -> &mut OrderFlowPanel {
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
