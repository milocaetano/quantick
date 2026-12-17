//! The workspace's adapter onto `quantick_control_handlers::chart`: the
//! window's style and the market's price tag switch, the pointer over a tab
//! and the launch's library. The panes' reads are
//! `quantick_control_handlers::chart::tab_pane`'s.

use quantick_chart::style::ChartStyle;
use quantick_control_handlers::chart::ChartPort;
pub(crate) use quantick_control_handlers::chart::chart_window_prevalidated;
use quantick_control_handlers::tab_doors::TabHooks;
pub(crate) use quantick_control_wire::chart::*;
use quantick_control_wire::interaction::CursorSnapshot;
use quantick_shell_runtime::operator_home::operator_paths;

use crate::app::control_host::WorkspaceRuntime;
use crate::shell::{EguiShell, Tab};
use quantick_stores::config::AppConfig;

impl ChartPort for WorkspaceRuntime {
    fn price_tag_progress(&self, tab_id: u64) -> bool {
        self.layout_state().bar_progress_on(tab_id)
    }

    fn chart_style(&self) -> &ChartStyle {
        &self.style
    }
}

/// The window's reads for the tab's control scopes: the pointer over its
/// panes and the launch's library.
impl TabHooks for EguiShell {
    fn cursor_snapshot(tab: &Tab, tab_id: u64, config: &AppConfig) -> CursorSnapshot {
        super::interaction::cursor_snapshot(tab, tab_id, config)
    }
    fn strategy_library() -> Option<&'static str> {
        operator_paths().strategies_dir.as_deref()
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
    chart_window_prevalidated(app, instance_id, query, &canonical_query, cursor, now)
}
