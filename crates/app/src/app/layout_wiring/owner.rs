//! The layout adapter as the owner the control plane's layout calls write
//! through, lent by `WorkspaceCalls` to the blanket `LayoutHost`.

use super::LayoutAdapter;
use crate::app::workspace_calls::WorkspaceCalls;
use crate::control::layout::{LayoutOwner, LayoutTab};
use crate::layouts::{LayoutBook, LayoutError, LayoutId};
use crate::pane::PaneSide;

impl quantick_control_handlers::TabDirectory for LayoutAdapter<'_> {
    fn active_tab_index(&self) -> usize {
        self.tabs.active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.tabs.position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.tabs.id_at(index)
    }
}

impl LayoutOwner for LayoutAdapter<'_> {
    fn layout_book(&self) -> &LayoutBook {
        self.store.book()
    }
    fn focused_pane_layout(&self) -> LayoutId {
        self.reads().focused_pane_layout()
    }
    fn shown_count(&self, layout: LayoutId) -> usize {
        self.reads().shown_count(layout)
    }
    fn switch_pane_layout(
        &mut self,
        tab_id: u64,
        side: PaneSide,
        layout: LayoutId,
    ) -> Result<bool, LayoutError> {
        LayoutAdapter::switch_pane_layout(self, tab_id, side, layout)
    }
    fn create_layout(&mut self, name: Option<&str>) -> Result<LayoutId, LayoutError> {
        LayoutAdapter::create_layout(self, name)
    }
    fn rename_layout(&mut self, layout: LayoutId, name: &str) -> Result<bool, LayoutError> {
        LayoutAdapter::rename_layout(self, layout, name)
    }
    fn move_context_pane(&mut self, tab_id: u64, from: usize, to: usize) -> bool {
        self.move_context_pane_at(tab_id, from, to)
    }
    fn layout_tab(&mut self, index: usize) -> Option<&mut dyn LayoutTab> {
        Some(self.tabs.get_mut(index)?)
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn LayoutOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        let runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        Box::new(layout_adapter!(runtime, calls.surfaces))
    }
}
