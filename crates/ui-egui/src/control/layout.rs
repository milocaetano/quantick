//! The window's adapter onto `quantick_control_handlers::layout`: the strip
//! as the workspace reports it. The layout calls validate and answer there,
//! and each tab acts in `quantick_control_handlers::tab_doors` as its own
//! strip, divider, rail, menu or header does.

use crate::app::GatewayPort;
use quantick_control_wire::workspace::LayoutTabSnapshot;

/// The strip as `observe.workspace` reports it: the focused pane's layout lit.
pub(crate) fn layout_tabs<P: GatewayPort + ?Sized>(app: &P) -> Vec<LayoutTabSnapshot> {
    let state = app.workspace().layout_state();
    let active = state.focused_pane_layout();
    quantick_control_handlers::layout::layout_tabs(state.layouts(), active, |id| {
        state.shown_count(id)
    })
}
