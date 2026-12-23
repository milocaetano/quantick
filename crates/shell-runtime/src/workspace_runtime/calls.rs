//! Runtime-owned control-plane workspace call helpers over [`WorkspaceRuntime`].

use quantick_chart_interaction::pane::{MenuIntent, PaneSide};
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_handlers::pane_menu::UNKNOWN_PANE;
use quantick_control_handlers::tab_index;
use quantick_drawings::presets::PresetStore;
use quantick_layers::ChartLayer;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::pane_menu_apply::{MenuWindow, PaneMenuWrite, apply_menu};

use crate::metrics::instant_now;

use super::WorkspaceRuntime;

impl<S: TabShell> WorkspaceRuntime<S> {
    /// Ensure `(tab, pane)` names a live pane in the workspace.
    pub fn require_pane(&self, tab: u64, pane: u64) -> Result<(), ControlError> {
        let tabs = &self.tabs;
        quantick_control_handlers::chart_settings::require_pane(tabs, tab, pane, |index, pane| {
            tabs.get(index)
                .is_some_and(|tab| tab.panes().any(|(held, _)| held.id == pane))
        })
    }

    /// Resolve `(tab_id, pane_id, layer_id)` to `(tab_index, side, layer)`.
    #[must_use]
    pub fn resolve_chart_layer(
        &self,
        tab_id: u64,
        pane_id: u64,
        layer_id: &str,
    ) -> Option<(usize, PaneSide, ChartLayer)> {
        let index = self.tabs.position(tab_id)?;
        let tab = self.tabs.get(index)?;
        let (pane, side) = tab.panes().find(|(pane, _)| pane.id == pane_id)?;
        let layer = pane.layers.registry().resolve(layer_id)?;
        Some((index, side, layer))
    }

    /// Apply a pane-menu intent on `(tab, pane)` and return `(tab_index, missed)`
    /// so the caller can flush any deferred layer actions on `tab_index`.
    pub fn invoke_pane_menu(
        &mut self,
        presets: &PresetStore,
        tab: u64,
        pane: u64,
        choice: MenuIntent,
    ) -> Result<(usize, bool), ControlError>
    where
        S::Flow: quantick_orderflow::ConfigDoor,
    {
        let index = tab_index(&self.tabs, Some(WireU64::new(tab)))?;
        let settings = self.workspace.files.canvas_settings();
        let tab = self.tabs.runtime_mut(index);
        let mut panes = std::iter::once(&mut tab.flow_pane).chain(&mut tab.time_panes);
        let pane = panes
            .find(|held| held.id == pane)
            .ok_or_else(|| ControlError::invalid_request(UNKNOWN_PANE))?;
        let seat = (&mut tab.core.market.strategies, &mut *tab.paper);
        let window = MenuWindow::new(settings, seat, presets, false, instant_now());
        let side = pane.axis_side();
        let missed = apply_menu(PaneMenuWrite::of(&mut **pane, side), window, choice).missed;
        Ok((index, missed))
    }
}
