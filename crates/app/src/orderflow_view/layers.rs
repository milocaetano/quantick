//! The order-flow view as the layer policy's owner: the door each
//! [`OrderflowSwitch`] writes through. Its reads are its config's
//! ([`quantick_ui_model::pane_layers`]).
use super::OrderflowView as V;
pub(crate) use quantick_chart::orderflow_layers::{
    bbo_lines_block, bbo_lines_drawn, native_tape_block,
};
use quantick_layers::OrderflowSwitch;
use quantick_orderflow::HeatmapConfig;
use quantick_ui_model::pane_layers::FlowLayers;
/// Indexed by [`OrderflowSwitch`], in its declaration order.
const WRITES: [fn(&mut V, bool); 12] = [
    V::set_lane_enabled,
    V::set_lane_depth_visible,
    V::set_lane_bubbles_enabled,
    V::set_depth_visible,
    V::set_bubbles_enabled,
    V::set_lane_marks_visible,
    V::set_legend_visible,
    V::set_gaps_visible,
    // A preset switch: one config field, through the one door every change uses.
    |view, on| commit(view, |config| config.volume_dots.enabled = on),
    |view, on| commit(view, |config| _ = config.live_lane.set_tape_only(on)),
    |view, on| commit(view, |config| config.live_lane.native_tape = on),
    |view, on| commit(view, |config| config.live_lane.bbo_lines = on),
];
fn commit(view: &mut V, change: impl FnOnce(&mut HeatmapConfig)) {
    view.edit_config(change);
}
/// Move `switch` on `view` through the door its toolbar or menu uses.
pub(crate) fn set_layer_switch(view: &mut V, switch: OrderflowSwitch, visible: bool) {
    (WRITES[switch as usize])(view, visible);
}
impl FlowLayers for V {
    fn config(&self) -> &HeatmapConfig {
        self.cached_config()
    }
    fn set_switch(&mut self, switch: OrderflowSwitch, on: bool) {
        set_layer_switch(self, switch, on);
    }
    fn restore_tape(&mut self, on: bool) {
        self.edit_lane(|lane| lane.restore_enabled(on));
    }
}
