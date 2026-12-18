//! Thin egui-side adapter over [`quantick_shell_runtime::chart_settings`].
use super::arrangement_host::ArrangementHost;
use super::chart_layers_wiring::LayerWiring;
use crate::pane::{ChartPane, PaneSide};
use crate::shell::EguiShell;
use crate::style::ChartStyle;
use crate::surfaces::{HostIntent, Surfaces};
use eframe::egui;
use quantick_chart::pane_style::StyleTarget;
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_shell_runtime::chart_settings::{self as host, ChartSettingsHost};
use quantick_stores::candle_presets::PresetError;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_ui_model::chart_settings::{Intent, Persistence, State};

impl LayerWiring<'_> {
    fn settings_host(&mut self) -> ChartSettingsHost<'_, EguiShell> {
        ChartSettingsHost {
            tabs: self.tabs,
            style: self.style,
            appearance: self.appearance,
            style_revision: self.style_revision,
            state: self.chart_settings,
            path: crate::store_home::path,
        }
    }
    pub(crate) fn apply_editor_style(&mut self, style: ChartStyle) -> Result<(), PresetError> {
        self.settings_host().apply_editor_style(style)
    }
    pub(crate) fn chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        self.settings_host().chart_settings(input)
    }
    pub(crate) fn log_editor_style(&mut self, preset: Option<crate::style::CandlePreset>) {
        self.settings_host().log_editor_style(preset);
    }
    pub(crate) fn open_target_settings(
        &mut self,
        tab: ChartSettingsTab,
        requested: Option<StyleTarget>,
    ) {
        self.settings_host().open_target_settings(tab, requested);
    }
    pub(crate) fn open_settings(&mut self, tab: ChartSettingsTab) {
        self.open_target_settings(tab, None);
    }
}

pub(crate) fn prepare<'a>(
    ctx: &egui::Context,
    registry: &mut Surfaces,
    tabs: &'a ArrangementHost,
    focused_side: PaneSide,
    style: &ChartStyle,
    footprint_config: &FootprintConfig,
) -> (&'a ChartPane, Option<StyleTarget>) {
    let state = &mut registry.chart_settings.model_state;
    let (editor_pane, focused_pane, pinned) =
        host::prepare_target(state, tabs, focused_side, crate::store_home::path);
    let palette = editor_pane.palette(ctx);
    let editor_style = editor_pane
        .presentation
        .candles
        .resolve(style, &palette.resolved);
    registry.update(HostIntent::ChartSettings(Box::new(Intent::Refresh {
        style: editor_style,
        footprint: focused_pane.footprint_config(footprint_config).clone(),
        target: format!("{} chart", focused_side.title().to_lowercase()),
        customized: focused_pane.presentation.footprint.config.is_own(),
    })));
    (editor_pane, pinned)
}

pub(crate) fn complete(
    state: &mut State,
    pinned: Option<StyleTarget>,
    active_tab: u64,
    editor_pane: &ChartPane,
) {
    host::complete::<EguiShell>(state, pinned, active_tab, editor_pane);
}

pub(crate) fn persist(state: &mut State, requests: Vec<Persistence>) {
    host::persist(state, requests, crate::store_home::path);
}

#[cfg(test)]
#[path = "../surfaces/chart_settings/tests/mod.rs"]
mod view_tests;
