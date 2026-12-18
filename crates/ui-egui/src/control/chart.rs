//! The window's hooks onto `quantick_control_handlers::chart`: the pointer
//! over a tab, its order-flow panes and the launch's library. The panes'
//! reads are `quantick_control_handlers::chart::tab_pane`'s; the workspace's
//! own are `quantick_shell_runtime::workspace_runtime`'s.

use quantick_control_handlers::tab_doors::TabHooks;
pub(crate) use quantick_control_wire::chart::*;
use quantick_control_wire::interaction::CursorSnapshot;
use quantick_shell_runtime::operator_home::operator_paths;

use crate::shell::{EguiShell, Tab};
use quantick_stores::config::AppConfig;

/// The window's reads for the tab's control scopes: the pointer over its
/// panes, the panes as the order-flow scopes read them, and the launch's
/// library.
impl TabHooks for EguiShell {
    fn cursor_snapshot(tab: &Tab, tab_id: u64, config: &AppConfig) -> CursorSnapshot {
        super::interaction::cursor_snapshot(tab, tab_id, config)
    }
    fn strategy_library() -> Option<&'static str> {
        operator_paths().strategies_dir.as_deref()
    }
    fn visit_orderflow_panes(
        tab: &Tab,
        window: &quantick_stores::footprint_config::FootprintConfig,
        visit: &mut dyn FnMut(&[quantick_control_handlers::orderflow::OrderflowPaneEntry<'_>]),
    ) {
        crate::shell::visit_orderflow_panes(tab, window, visit);
    }
}

#[cfg(test)]
use quantick_control::error::ControlError;

/// Read one append-only page of closed chart bars, stamped now.
#[cfg(test)]
pub(crate) fn chart_window(
    app: &crate::app::ControlWindow,
    instance_id: &quantick_control::id::InstanceId,
    query: &ChartWindowQuery,
    cursor: Option<&quantick_control::cursor::PageCursor>,
) -> Result<ChartWindowPage, ControlError> {
    let canonical_query = serde_json::to_value(query)
        .map_err(|error| ControlError::invalid_request(format!("invalid chart query: {error}")))?;
    let now = quantick_shell_runtime::metrics::wall_clock_ms();
    quantick_control_handlers::chart::chart_window_prevalidated(
        app,
        instance_id,
        query,
        &canonical_query,
        cursor,
        now,
    )
}
