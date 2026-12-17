//! The window's pane job: resolve the addressed pane, which serves its own
//! axis, marks, bubble and tape calls.
use super::addressed_pane::pane;
use crate::app::control_host::ControlPort;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::addressed_pane::AddressedPanePort;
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
