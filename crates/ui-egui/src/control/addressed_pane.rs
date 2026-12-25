//! The addressed pane, resolved for the calls that act on it: the pane
//! `quantick_control_handlers::addressed_pane::AddressedPanePort` lends, whose
//! axis, marks, bubble and tape doors are control-handlers' `pane_doors`.
use crate::app::{GatewayPort, TabsPort};
use crate::pane::ChartPane;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::tab_index;

pub(super) fn invalid(error: impl ToString) -> ControlError {
    ControlError::invalid_request(error.to_string())
}

/// The pane a call names, on the tab it names.
pub(super) fn pane<P: TabsPort + GatewayPort + ?Sized>(
    app: &mut P,
    tab_id: WireU64,
    pane_id: WireU64,
) -> Result<&mut ChartPane, ControlError> {
    let index = tab_index(app.tab_reads().tabs(), Some(tab_id))?;
    let tab = app.tabs_mut().tab_at_mut(index);
    tab.ok_or_else(|| invalid("the tab closed while the call ran"))?
        .panes_mut()
        .find(|pane| pane.id == pane_id.get())
        .ok_or_else(|| invalid("the call names an unknown pane on the requested tab"))
}
