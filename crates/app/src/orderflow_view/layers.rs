//! The order-flow view as the layer policy's config door: every switch is
//! written by [`quantick_chart::orderflow_layers`] and committed here.
use super::OrderflowView as V;
pub(crate) use quantick_chart::orderflow_layers::{
    bbo_lines_block, bbo_lines_drawn, native_tape_block,
};
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
impl ConfigDoor for V {
    fn config(&self) -> &HeatmapConfig {
        self.cached_config()
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        V::edit_config(self, edit)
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
