//! The pane's address for the headless layer views
//! ([`quantick_ui_model::pane_layers`]), on the order-flow view.
use crate::orderflow_view::OrderflowView;
use quantick_ui_model::pane_layers as views;

pub(crate) type PaneLayerRead<'a> = views::PaneLayerRead<'a, OrderflowView>;
pub(crate) type PaneLayerWrite<'a> = views::PaneLayerWrite<'a, OrderflowView>;
