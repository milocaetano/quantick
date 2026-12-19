//! Keeping the chart layers and what the panes do with them in step.
//!
//! The ports [`TabLayers`] works over, the market settings a switch files its
//! progress wish in, and the chart settings window's state the chart style
//! edits come from ([`ChartSettingsHost`]). What a switch, a restore or a
//! maintain does is `quantick_session::tab_layers`'; the window lends its
//! pointer as a plain `bool`.

use std::path::PathBuf;

use quantick_appearance::Appearance;
use quantick_chart::pane_style::StyleTarget;
use quantick_chart::style::{CandlePreset, ChartStyle};
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_layers::{ChartLayer, LayerRegistry};
use quantick_orderflow::ConfigDoor;
use quantick_session::tab::Tab;
use quantick_session::tab_layers::TabLayers;
use quantick_session::tab_shell::TabShell;
use quantick_stores::candle_presets::PresetError;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_ui_model::chart_settings::{FootprintChange, State};
use quantick_ui_model::tab_layout::market_of;
use quantick_workspace::arrangement::Arrangement;

use crate::chart_settings::ChartSettingsHost;
use crate::metrics::instant_now;
use crate::workspace_runtime::WorkspaceRuntime;
use crate::workspace_store::WorkspaceStore;

/// The ports a layer effect can land on: the tabs whose panes hold the
/// switches, the store that files them, the shared style the grid lives in,
/// and the footprint's window-wide setup with its settings window.
pub struct LayerWiring<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub workspace: &'a mut WorkspaceStore,
    pub style: &'a mut ChartStyle,
    pub appearance: &'a Appearance,
    pub style_revision: &'a mut u64,
    pub footprint_config: &'a mut FootprintConfig,
    pub chart_settings: &'a mut State,
    /// Where a cockpit store's file lives this run.
    pub path: fn(&str) -> PathBuf,
}

impl<'a, S: TabShell + 'static> LayerWiring<'a, S>
where
    S::Flow: ConfigDoor,
{
    /// The ports over the workspace and the chart settings window's state.
    pub fn of(runtime: &'a mut WorkspaceRuntime<S>, chart_settings: &'a mut State) -> Self {
        Self {
            tabs: &mut runtime.tabs,
            workspace: &mut runtime.workspace,
            style: &mut runtime.style,
            style_revision: &mut runtime.style_revision,
            footprint_config: &mut runtime.footprint_config,
            chart_settings,
            appearance: &runtime.appearance,
            path: runtime.home.path,
        }
    }

    /// The layer owner over these ports ([`TabLayers`]).
    fn owner(&mut self) -> TabLayers<'_, S> {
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
    pub fn set_visible(&mut self, tab: usize, side: PaneSide, layer: ChartLayer, visible: bool) {
        let progress = self.owner().set_visible(tab, side, layer, visible);
        self.settle_bar_progress(tab, progress);
    }

    /// What a pane's layer menu on tab `tab` (an index; the active tab when
    /// `None`) could not switch itself ([`TabLayers::apply_actions`]).
    ///
    /// Drained right after the canvas or the named call, so the frame that
    /// clicked the entry is the frame that applies it.
    pub fn apply_actions(&mut self, tab: Option<usize>) {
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

    /// Switch the progress line on tab `tab`'s market's price tag, saved with
    /// the market settings; whether it changed, `None` for a tab that is gone.
    /// The one writer, for the named call and the axis menu's drained wish.
    /// The read is `quantick_ui_model::tab_layout::LayoutRead::bar_progress_on`.
    pub fn set_bar_progress(&mut self, tab: u64, on: bool) -> Option<bool> {
        let (venue, symbol) = market_of(self.tabs.by_id(tab)?);
        let market = self.workspace.files.layouts_mut().market_mut();
        Some(market.set_bar_progress(venue, symbol, on, instant_now()))
    }

    /// Apply what the footprint settings window settled on
    /// ([`TabLayers::apply_footprint`]).
    pub fn apply_footprint_change(&mut self, change: FootprintChange) {
        let edited = match change {
            FootprintChange::Applied(edited) => Some(*edited),
            FootprintChange::ResetToDefault => None,
        };
        self.owner().apply_footprint(edited);
    }

    /// File the layer mask and the asset bubble settings
    /// ([`TabLayers::maintain`]); a held pointer defers the bubbles.
    pub fn maintain(&mut self, pointer_down: bool) {
        self.owner().maintain(pointer_down);
    }

    /// Put the saved layer states back on every pane, of the layers `registry`
    /// holds.
    pub fn restore(&mut self, registry: &LayerRegistry) {
        self.owner().restore(registry);
    }

    fn settings_host(&mut self) -> ChartSettingsHost<'_, S> {
        ChartSettingsHost {
            tabs: self.tabs,
            style: self.style,
            appearance: self.appearance,
            style_revision: self.style_revision,
            state: self.chart_settings,
            path: self.path,
        }
    }
    /// [`ChartSettingsHost::apply_editor_style`].
    ///
    /// # Errors
    /// A preset the store refuses.
    pub fn apply_editor_style(&mut self, style: ChartStyle) -> Result<(), PresetError> {
        self.settings_host().apply_editor_style(style)
    }
    /// [`ChartSettingsHost::chart_settings`].
    ///
    /// # Errors
    /// A preset the store refuses.
    pub fn chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        self.settings_host().chart_settings(input)
    }
    pub fn log_editor_style(&mut self, preset: Option<CandlePreset>) {
        self.settings_host().log_editor_style(preset);
    }
    pub fn open_target_settings(&mut self, tab: ChartSettingsTab, requested: Option<StyleTarget>) {
        self.settings_host().open_target_settings(tab, requested);
    }
    pub fn open_settings(&mut self, tab: ChartSettingsTab) {
        self.open_target_settings(tab, None);
    }
}
