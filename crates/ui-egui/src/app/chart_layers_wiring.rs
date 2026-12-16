//! Keeping the chart layers and what the panes do with them in step.
//!
//! The window's side of the wire: the ports [`TabLayers`] works over, the
//! pointer and the market settings it cannot reach, and the settings window
//! the chart style edits come from. What a switch, a restore or a maintain
//! does is `quantick_session::tab_layers`'.

use crate::shell::EguiShell;
use crate::style::ChartStyle;
use crate::surfaces::{ChartSettingsSurface, FootprintChange};
use eframe::egui;
use quantick_layers::ChartLayer;
use quantick_session::tab_layers::TabLayers;
use quantick_shell_runtime::workspace_store::WorkspaceStore;
use quantick_stores::footprint_config::FootprintConfig;

use super::arrangement_host::ArrangementHost;

/// The ports a layer effect can land on: the tabs whose panes hold the
/// switches, the store that files them, the shared style the grid lives in,
/// and the footprint's window-wide setup with its settings window.
pub(crate) struct LayerWiring<'a> {
    pub(super) tabs: &'a mut ArrangementHost,
    pub(super) workspace: &'a mut WorkspaceStore,
    pub(super) style: &'a mut ChartStyle,
    pub(super) appearance: &'a quantick_appearance::Appearance,
    pub(super) style_revision: &'a mut u64,
    pub(super) footprint_config: &'a mut FootprintConfig,
    pub(super) chart_settings: &'a mut ChartSettingsSurface,
}

impl<'a> LayerWiring<'a> {
    /// The ports over the bound workspace and the chart settings window.
    pub(super) fn of(
        runtime: &'a mut super::workspace_runtime::WorkspaceRuntime,
        chart_settings: &'a mut ChartSettingsSurface,
    ) -> Self {
        Self {
            tabs: &mut runtime.tabs,
            workspace: &mut runtime.workspace,
            style: &mut runtime.style,
            style_revision: &mut runtime.style_revision,
            footprint_config: &mut runtime.footprint_config,
            chart_settings,
            appearance: &runtime.appearance,
        }
    }

    /// The layer owner over these ports ([`TabLayers`]).
    fn owner(&mut self) -> TabLayers<'_, EguiShell> {
        TabLayers {
            tabs: self.tabs,
            files: &mut self.workspace.files,
            style: self.style,
            style_revision: self.style_revision,
            footprint_config: self.footprint_config,
        }
    }

    /// Switch one pane's layer the way its menu does, then apply what the
    /// switch left for the window — the control plane's `layers.*` door.
    pub(crate) fn set_visible(
        &mut self,
        tab: usize,
        side: crate::pane::PaneSide,
        layer: ChartLayer,
        visible: bool,
    ) {
        let progress = self.owner().set_visible(tab, side, layer, visible);
        self.settle_bar_progress(tab, progress);
    }

    /// What a pane's layer menu on tab `tab` (an index; the active tab when
    /// `None`) could not switch itself ([`TabLayers::apply_actions`]).
    ///
    /// Drained right after the canvas or the named call, so the frame that
    /// clicked the entry is the frame that applies it.
    pub(crate) fn apply_actions(&mut self, tab: Option<usize>) {
        let tab = tab.unwrap_or(self.tabs.active_index());
        let progress = self.owner().apply_actions(tab);
        self.settle_bar_progress(tab, progress);
    }

    /// The forming bar's progress wish, onto the market settings.
    fn settle_bar_progress(&mut self, tab: usize, progress: Option<bool>) {
        if let Some(on) = progress {
            self.set_bar_progress(self.tabs.id_at(tab), on);
        }
    }

    /// Apply what the footprint settings window settled on
    /// ([`TabLayers::apply_footprint`]).
    pub(crate) fn apply_footprint_change(&mut self, change: FootprintChange) {
        let edited = match change {
            FootprintChange::Applied(edited) => Some(*edited),
            FootprintChange::ResetToDefault => None,
        };
        self.owner().apply_footprint(edited);
    }

    /// File the layer mask and the asset bubble settings
    /// ([`TabLayers::maintain`]); a held pointer defers the bubbles.
    pub(crate) fn maintain(&mut self, ctx: &egui::Context) {
        let pointer_down = ctx.input(|input| input.pointer.any_down());
        self.owner().maintain(pointer_down);
    }

    /// Put the saved layer states back on every pane.
    pub(crate) fn restore(&mut self) {
        self.owner().restore(&crate::pane::registered_layers());
    }
}
