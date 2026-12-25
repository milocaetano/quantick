//! Which chart layers are painted across the window's tabs, and where each
//! choice is persisted.
//!
//! The canvas stacks a dozen independent things — resting liquidity, candles,
//! bubbles, indicator plots, drawings, the axes' grid, the last-price line, the
//! backfill divider, the crosshair. The right-click layer menu is one place to
//! switch any of them off.
//!
//! It is deliberately *not* a second copy of their state. Each entry resolves
//! to the one field that already owns that layer (see
//! [`crate::pane_layers::PaneLayerRead`]), so the menu and the toolbar/dock can
//! never disagree about a pixel.
//!
//! The layers belong to the pane that draws them (§11: the flow pane has the
//! tape and everything read off it, the time pane has neither), so each pane
//! answers for its own canvas. Two of them are not the pane's to switch — the
//! grid lives in the window's shared chart style, and the forming bar's
//! progress in the market settings — so the menu records those as
//! [`quantick_layers::LayerActions`] and [`TabLayers::apply_actions`] settles
//! them.
//!
//! One layer is switchable but persisted elsewhere: the live lane's marks
//! belong to the order-flow preset, which a feed may declare and the dock
//! saves as a unit. The tape's own three — whether it is on the canvas at all,
//! and which of its two flow layers it draws — *are* stored in the layer file,
//! because the preset refuses to carry a switch.
//!
//! The file itself — its shipped default, the overlay of the trader's answers
//! on it, and the write — is [`quantick_stores::chart_layers`]'s. This module
//! walks the live panes. Owner: `quantick_session`; the window lends it the
//! ports and keeps the input, the menus and the paint.

use quantick_chart::style::ChartStyle;
use quantick_layers::{ChartLayer, LayerRegistry, LayerSource};
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::workspace_files::WorkspaceFiles;
use quantick_workspace::arrangement::Arrangement;

use crate::pane_layers::FlowLayers;
use crate::pane_stack::TabPane;
use crate::tab::Tab;
use crate::tab_shell::TabShell;
use quantick_chart_interaction::pane::PaneSide;

/// The ports a layer effect can land on: the tabs whose panes hold the
/// switches, the files that keep them, the shared style the grid lives in
/// and the footprint's window-wide setup.
pub struct TabLayers<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub files: &'a mut WorkspaceFiles,
    pub style: &'a mut ChartStyle,
    /// Bumped whenever the grid moves: the renderer and style log read it.
    pub style_revision: &'a mut u64,
    pub footprint_config: &'a mut FootprintConfig,
}

impl<S: TabShell> TabLayers<'_, S>
where
    S::Flow: FlowLayers,
{
    /// Switch one pane's layer the way its menu does, then apply what the
    /// switch left behind; the bar-progress wish goes back to the caller.
    pub fn set_visible(
        &mut self,
        tab: usize,
        side: PaneSide,
        layer: ChartLayer,
        visible: bool,
    ) -> Option<bool> {
        if matches!(layer, ChartLayer::Grid | ChartLayer::TimeGrid) {
            let candles = &mut self
                .tabs
                .runtime_mut(tab)
                .pane_mut(side)
                .presentation
                .candles;
            if layer == ChartLayer::Grid {
                candles.set_grid(self.style, visible);
            } else {
                candles.set_time_grid(self.style, visible);
            }
            *self.style_revision = self.style_revision.saturating_add(1);
            return None;
        }
        self.tabs.runtime_mut(tab).pane_mut(side).set_layer_visible(
            layer,
            visible,
            &mut self.files.layers_mut().actions,
        );
        self.apply_actions(tab)
    }

    /// Settle what a pane's layer menu on tab `tab` could not switch itself:
    /// the grid onto its pane, the footprint onto its file. The forming bar's
    /// progress is the market settings' and goes back to the caller.
    pub fn apply_actions(&mut self, tab: usize) -> Option<bool> {
        let actions = std::mem::take(&mut self.files.layers_mut().actions);
        if actions.grid.is_some() || actions.time_grid.is_some() {
            let tab = self.tabs.runtime_mut(tab);
            let side = match actions.grid_pane {
                Some(id) => tab
                    .panes()
                    .find(|(pane, _)| pane.id == id)
                    .map(|(_, side)| side),
                None => Some(tab.focused_side()),
            };
            if let Some(side) = side {
                let candles = &mut tab.pane_mut(side).presentation.candles;
                if let Some(visible) = actions.grid {
                    candles.set_grid(self.style, visible);
                }
                if let Some(visible) = actions.time_grid {
                    candles.set_time_grid(self.style, visible);
                }
                *self.style_revision = self.style_revision.saturating_add(1);
            }
        }
        if actions.footprint_changed {
            let _ = quantick_stores::footprint_config::save(
                self.files.footprint_settings_path(),
                self.footprint_config,
            );
        }
        actions.bar_progress
    }

    /// Apply what the footprint settings window settled on: `Some` edited
    /// setup, or `None` to put the focused pane back on the window default.
    ///
    /// Whatever is edited also becomes the window default, which is what a
    /// trader configuring their first chart means; a second chart diverges
    /// only when they configure it too. A tab keeps its own style: see
    /// `quantick_stores::chart_footprint`.
    pub fn apply_footprint(&mut self, edited: Option<FootprintConfig>) {
        let tab = self.tabs.runtime_mut(self.tabs.active_index());
        let side = tab.focused_side();
        let config = &mut tab.pane_mut(side).presentation.footprint.config;
        let Some(edited) = edited else {
            config.set_own(None);
            return;
        };
        config.set_own(Some(edited.clone()));
        *self.footprint_config = edited;
        for pane in self.tabs.iter_mut().flat_map(|tab| tab.panes_mut()) {
            pane.presentation
                .footprint
                .config
                .follow(self.footprint_config);
        }
        let _ = quantick_stores::footprint_config::save(
            self.files.footprint_settings_path(),
            self.footprint_config,
        );
    }

    /// File the active tab's flow-pane layer mask when it moved, and each
    /// tab's asset bubble settings once the pointer lets go of any drag
    /// (`pointer_down` false) — then write them, once per change.
    pub fn maintain(&mut self, pointer_down: bool) {
        let tab_id = self.tabs.id_at(self.tabs.active_index());
        let tab = self.tabs.runtime_mut(self.tabs.active_index());
        (tab.flow_pane.layer_read()).maintain(self.files, tab_id, self.style);
        if tab.tape_mut().settle_old_tape_fold() {
            let states = tab.flow_pane.layer_read().states(self.style);
            let _ = quantick_stores::chart_layers::save(self.files.chart_layers_path(), &states);
        }
        if !pointer_down {
            self.tabs.iter_mut().for_each(Tab::sync_asset_bubbles);
        }
        self.files.bubble_assets().borrow_mut().flush();
    }

    /// Put the saved layer states back on every pane.
    pub fn restore(&mut self, registry: &LayerRegistry) {
        let active = self.tabs.active_index();
        restore(self.files, self.tabs, active, self.style, registry);
    }
}

/// Put the layer states saved in `files` back on every pane of `tabs`, the
/// grid on `style`, and rebaseline the mask of tab `active`'s flow pane.
pub fn restore<S: TabShell>(
    files: &mut WorkspaceFiles,
    tabs: &mut Arrangement<Tab<S>>,
    active: usize,
    style: &mut ChartStyle,
    registry: &LayerRegistry,
) where
    S::Flow: FlowLayers,
{
    let defaults = quantick_stores::chart_layers::load(files.chart_layers_path(), registry);
    if defaults.is_empty() {
        tracing::error!(target: "quantick::app", schema_version = 1_u8,
            event_code = "CHART_LAYERS_UNAVAILABLE", path = %files.chart_layers_path().display(),
            action = "keep_code_defaults", "no layer visibility to apply; the shipped config did not parse");
    } else {
        for (&layer, &visible) in &defaults {
            if layer.0.source == LayerSource::Grid {
                style.canvas.grid_enabled = visible;
            }
        }
        for pane in tabs.iter_mut().flat_map(Tab::panes_mut) {
            pane.apply_layer_states(&defaults);
        }
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "CHART_LAYERS_RESTORED", path = %files.chart_layers_path().display(),
            off = defaults.values().filter(|visible| !**visible).count(), layers = defaults.len(),
            "chart layer visibility restored");
    }
    files.layers_mut().rebaseline(
        tabs.id_at(active),
        tabs[active].flow_pane.layer_read().mask(style),
    );
}

#[cfg(test)]
#[path = "tab_layers_tests.rs"]
mod tests;
