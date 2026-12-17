//! The control plane's owners over the workspace runtime that paint nothing:
//! the tab directory, the annotate tier's tabs and panes, and the order-flow
//! panel's seat. They reach the window only through the arrangement's chrome
//! port ([`ArrangementChrome`]); the window lends that port and converts its
//! calls into these owners.

use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::annotate::{
    AnnotateOwner, AnnotatedPane, PaneSide, annotated_side, pane_side,
};
use quantick_control_handlers::orderflow_settings::{OrderflowSettingsOwner, PanelSeat};
use quantick_control_handlers::{TabDirectory, tab_index};
use quantick_drawings::presets::PresetStore;
use quantick_drawings::{DrawingTool, NewDrawing};
use quantick_session::tab_shell::TabShell;

use crate::arrangement_adapter::ArrangementChrome;
use crate::workspace_runtime::WorkspaceRuntime;

/// The workspace's surface-free owners for one call: the runtime, the
/// preset bank new objects open with, and the window's chrome.
pub struct WorkspaceOwners<'a, S: TabShell + 'static, C> {
    pub runtime: &'a mut WorkspaceRuntime<S>,
    pub presets: &'a PresetStore,
    pub chrome: C,
}

impl<S: TabShell + 'static, C> TabDirectory for WorkspaceOwners<'_, S, C> {
    fn active_tab_index(&self) -> usize {
        self.runtime.tabs.active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.runtime.tabs.position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.runtime.tabs.id_at(index)
    }
}

/// The annotate tier's tabs and panes, and the preset bank new objects open with.
impl<S: TabShell + 'static, C> AnnotateOwner for WorkspaceOwners<'_, S, C>
where
    S::Pane: AnnotatedPane,
{
    fn tab_count(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn drawing_side(&self, index: usize) -> PaneSide {
        annotated_side(self.runtime.tabs[index].drawing_side())
    }
    fn time_pane_count(&self, index: usize) -> usize {
        self.runtime.tabs[index].time_panes.len()
    }
    fn sides(&self, index: usize) -> Vec<PaneSide> {
        let tab = &self.runtime.tabs[index];
        tab.sides().map(annotated_side).collect()
    }
    fn new_drawing(&self, index: usize, side: PaneSide, tool: DrawingTool) -> NewDrawing {
        let pane = &self.runtime.tabs[index].pane(pane_side(side)).drawings;
        pane.preset_context(self.presets).new_drawing(tool)
    }
    fn pane_mut(&mut self, index: usize, side: PaneSide) -> &mut dyn AnnotatedPane {
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.pane_mut(pane_side(side))
    }
}

/// The order-flow panel's calls resolve the tab among the workspace's own,
/// read the lights from its theme and ask the chrome whether the flow pane
/// was on screen.
impl<S: TabShell + 'static, C: ArrangementChrome<S>> OrderflowSettingsOwner
    for WorkspaceOwners<'_, S, C>
{
    fn panel_seat(&mut self, tab: u64) -> Result<PanelSeat<'_>, ControlError> {
        let index = tab_index(&self.runtime.tabs, Some(WireU64::new(tab)))?;
        let lights_offered = self.runtime.theme().has_lit_flow();
        let (tab, folds) = (self.runtime.tabs.with_panel_folds(index))
            .ok_or_else(|| ControlError::invalid_request("the tab closed while the call ran"))?;
        let flow_shown = self.chrome.flow_band_drawn(tab);
        let view = (tab.flow_pane.orderflow.as_mut())
            .ok_or_else(|| ControlError::invalid_request("the flow pane has no tape"))?;
        Ok(PanelSeat {
            panel: &mut view.settings_panel,
            folds,
            asset: &tab.core.symbol,
            flow_shown,
            lights_offered,
        })
    }
}
