//! What a closed tab leaves behind: nothing. Every owner beside the
//! arrangement that keys state by the tab or its panes forgets it.
//!
//! Contract: the host calls [`forget_tab`] once the arrangement has let the
//! tab go and before its panes drop; it keeps the close log and the drop.

use quantick_chart::indicator_registry::IndicatorRegistry;
use quantick_stores::workspace_files::WorkspaceFiles;

#[cfg(test)]
#[path = "tab_lifetime_tests.rs"]
mod tab_lifetime_tests;

/// Retire `tab`: its indicator slots, its workspace book row and the layout
/// membership of each of its `panes`.
pub fn forget_tab(
    registry: &mut IndicatorRegistry,
    files: &mut WorkspaceFiles,
    tab: u64,
    panes: impl IntoIterator<Item = u64>,
) {
    registry.forget_tab(tab);
    files.book_mut().forget_tab(tab);
    let layouts = files.layouts_mut().session_mut();
    panes.into_iter().for_each(|pane| layouts.remove_pane(pane));
}
