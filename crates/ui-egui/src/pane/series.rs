//! The window's side of the pane's series: the order-flow view hearing what
//! the headless core (`quantick_session::pane_core`) decides.

use crate::orderflow_view::OrderflowView;

use quantick_session::pane_core::FlowWrapper;

// `PaneCore` names this view as its flow; it hears what the pane it wraps hears.
impl FlowWrapper for OrderflowView {}
