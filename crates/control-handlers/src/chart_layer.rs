//! One pane's layer as its menu reads it: what `layers.visibility.set` asks
//! the pane for ([`crate::chart::ChartPaneSource::layer`]).
use quantick_control_wire::layers::LayerSnapshot;
use quantick_layers::LayerBlock;

/// One layer of one pane, as its menu reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerRead {
    pub layer: LayerSnapshot,
    /// Why the menu greys the switch out, when it does.
    pub blocked: Option<LayerBlock>,
}
