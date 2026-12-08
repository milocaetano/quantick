//! The window's pane job: resolve the addressed pane, which serves its own
//! axis, marks, bubble and tape calls; the workspace lends the theme a whole
//! look is dressed in.
use super::addressed_pane::pane;
use crate::app::control_host::{ControlPort, WorkspaceRuntime};
use quantick_appearance::orderflow::OrderflowAppearance;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::addressed_pane::AddressedPanePort;
use quantick_control_handlers::bubble_pane::BubbleTheme;
impl BubbleTheme<OrderflowAppearance> for WorkspaceRuntime {
    fn bubble_theme(&self) -> OrderflowAppearance {
        self.theme().orderflow
    }
}
impl AddressedPanePort for dyn ControlPort {
    type Pane = crate::pane::ChartPane;
    fn addressed_pane(
        &mut self,
        tab: WireU64,
        id: WireU64,
    ) -> Result<&mut Self::Pane, ControlError> {
        pane(self, tab, id)
    }
}
