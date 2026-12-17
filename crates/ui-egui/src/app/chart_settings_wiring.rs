//! Adapters between stable pane appearance owners and the existing settings surface.
use super::arrangement_host::ArrangementHost;
use super::chart_layers_wiring::LayerWiring;
use crate::pane::{ChartPane, PaneSide};
use crate::style::ChartStyle;
use crate::surfaces::{HostIntent, Surfaces};
use eframe::egui;
use quantick_chart::pane_style::{ChartSurface, StyleSurface, StyleTarget};
use quantick_control_handlers::chart_settings as settings;
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_stores::candle_presets::PresetError;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::{candle_settings::CandleSettings, footprint_presets::PresetStore};
use quantick_ui_model::Model as _;
use quantick_ui_model::chart_settings::{Intent, Model, Persistence, State};
use quantick_ui_model::error::ModelError;

fn pane_side(tab: &crate::shell::Tab, target: StyleTarget) -> Option<PaneSide> {
    tab.panes()
        .find(|(pane, _)| pane.id == target.pane_id)
        .map(|(_, side)| side)
}

fn target_pane(
    tabs: &mut ArrangementHost,
    target: StyleTarget,
) -> Result<&mut ChartPane, PresetError> {
    tabs.by_id_mut(target.tab_id)
        .and_then(|tab| pane_side(tab, target).map(|side| tab.pane_mut(side)))
        .ok_or(PresetError::Refused(
            "the addressed chart pane no longer exists; open settings on a live pane",
        ))
}

impl LayerWiring<'_> {
    fn focused_target(&self) -> StyleTarget {
        let tab = &self.tabs[self.tabs.active_index()];
        StyleTarget {
            tab_id: self.tabs.active_id(),
            pane_id: tab.focused_pane().id,
        }
    }
    /// Apply a UI result only to the editor's still-live pinned target.
    pub(crate) fn apply_editor_style(&mut self, style: ChartStyle) -> Result<(), PresetError> {
        let editor = &mut self.chart_settings.editor;
        let target = editor
            .target
            .ok_or(PresetError::Refused("no chart editor target"))?;
        let pane = target_pane(self.tabs, target);
        let context = pane
            .as_ref()
            .ok()
            .map(|pane| pane.presentation.candles.context());
        settings::require_editor(editor.observe(target, context))?;
        pane?.presentation.candles.set(style);
        *self.style_revision = self.style_revision.saturating_add(1);
        Ok(())
    }
    pub(crate) fn chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        initialize(self.chart_settings);
        let focused = self.focused_target();
        let state = &mut *self.chart_settings;
        let target = state.editor.resolve(settings::requested(&input), focused);
        let theme = self.appearance.resolved();
        let pane = target_pane(self.tabs, target);
        let addressed = pane.as_deref().ok();
        let context = addressed.map(|pane| pane.presentation.candles.context());
        let available = state.editor.observe(target, context);
        let current = settings::addressed_style(
            &input,
            addressed.map(|pane| {
                pane.presentation
                    .candles
                    .resolve_surface(self.style, theme, pane.surface())
            }),
            available,
        );
        let surface = StyleSurface::new(
            theme,
            addressed.map_or(ChartSurface::Paper, ChartPane::surface),
        );
        let applied = settings::apply(
            &mut state.session,
            state
                .candles
                .as_mut()
                .ok_or(PresetError::Refused("the candle presets are unavailable"))?,
            input,
            current.map(|_| target),
            current,
            surface,
        )?;
        state.editor.observe(target, context);
        Model::update(state, Intent::SessionChanged(applied.style.or(current)));
        if let Some(style) = applied.style {
            pane?.presentation.candles.set(style);
            *self.style_revision = self.style_revision.saturating_add(1);
            super::health::emit_style_changed(&style, *self.style_revision, applied.preset);
        }
        Ok(applied.result)
    }
    pub(crate) fn log_editor_style(&mut self, preset: Option<crate::style::CandlePreset>) {
        let theme = self.appearance.resolved();
        let editor = &self.chart_settings.editor;
        if let Some(target) = editor.target.or(editor.last_target)
            && let Ok(pane) = target_pane(self.tabs, target)
        {
            let style =
                pane.presentation
                    .candles
                    .resolve_surface(self.style, theme, pane.surface());
            super::health::emit_style_changed(&style, *self.style_revision, preset);
        }
    }
    pub(crate) fn open_target_settings(
        &mut self,
        tab: ChartSettingsTab,
        requested: Option<StyleTarget>,
    ) {
        initialize(self.chart_settings);
        let target = requested.unwrap_or_else(|| self.focused_target());
        let theme = self.appearance.resolved();
        if let Ok(pane) = target_pane(self.tabs, target) {
            let style =
                pane.presentation
                    .candles
                    .resolve_surface(self.style, theme, pane.surface());
            let state = &mut *self.chart_settings;
            let context = Some(pane.presentation.candles.context());
            state.editor.observe(target, context);
            Model::update(
                state,
                Intent::Open {
                    tab,
                    target: Some(target),
                    style,
                },
            );
            state.editor.observe(target, context);
        }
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
    // Hooks can open inside draw_all, so even the first closed frame needs a refresh.
    let state = &mut registry.chart_settings.model_state;
    initialize(state);
    let pinned = state.editor.target;
    let target_tab = pinned.and_then(|target| tabs.by_id(target.tab_id));
    let target_pane = target_tab
        .zip(pinned)
        .and_then(|(tab, target)| pane_side(tab, target).map(|side| tab.pane(side)));
    let context = target_pane.map(|pane| pane.presentation.candles.context());
    if let Some(target) = pinned {
        state.editor.observe(target, context);
    }
    let focused_tab = &tabs[tabs.active_index()];
    let focused_pane = focused_tab.pane(focused_side);
    let editor_pane = target_pane.unwrap_or(focused_pane);
    let editor_tab = target_tab.unwrap_or(focused_tab);
    let palette = editor_pane.palette(ctx);
    let editor_style = editor_pane
        .presentation
        .candles
        .resolve(style, &palette.resolved);
    state.target_label = if let Some(target) = pinned.filter(|_| state.editor.stale) {
        format!(
            "Unavailable chart / tab {} / pane {}",
            target.tab_id, target.pane_id
        )
    } else {
        format!(
            "{} / {} / {} {} / pane {}",
            editor_tab.core.symbol,
            editor_tab.core.feed_id,
            if editor_pane.orderflow.is_some() {
                "Flow"
            } else {
                "Time"
            },
            editor_pane.series.bar_config(),
            editor_pane.id
        )
    };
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
    // A surface hook may have opened the editor inside draw_all.
    if state.is_open() && pinned.is_none() {
        let target = state.editor.target.unwrap_or(StyleTarget {
            tab_id: active_tab,
            pane_id: editor_pane.id,
        });
        let context = editor_pane.presentation.candles.context();
        state.editor.pin(target);
        state.editor.observe(target, Some(context));
    }
}

/// Load once at host entry, including control calls before the first paint.
pub(crate) fn initialize(state: &mut State) {
    if !state.loaded {
        reload(state);
    }
}
pub(crate) fn reload(state: &mut State) {
    if let Some(candles) = &mut state.candles {
        candles.reload_presets();
        state.footprint_presets = PresetStore::load(&crate::store_home::path(
            quantick_stores::footprint_presets::PRESETS_FILE,
        ));
        Model::update(state, Intent::StoresChanged);
    } else {
        Model::update(
            state,
            Intent::Loaded {
                candles: CandleSettings::open(crate::store_home::path(
                    quantick_stores::candle_presets::PRESETS_FILE,
                )),
                footprint: PresetStore::load(&crate::store_home::path(
                    quantick_stores::footprint_presets::PRESETS_FILE,
                )),
            },
        );
    }
}
pub(crate) fn persist(state: &mut State, requests: Vec<Persistence>) {
    for request in requests {
        match request {
            Persistence::SaveCandle { name, style } => {
                let result = state
                    .candles
                    .as_mut()
                    .ok_or_else(|| ModelError::host("Settings presets are not loaded"))
                    .and_then(|candles| {
                        candles
                            .save(&name, style)
                            .map(|_| ())
                            .map_err(|error| ModelError::host(error.message()))
                    });
                Model::update(state, Intent::CandleSaved { name, result });
            }
            Persistence::DeleteCandle(name) => {
                let result = state
                    .candles
                    .as_mut()
                    .ok_or_else(|| ModelError::host("Settings presets are not loaded"))
                    .and_then(|candles| {
                        candles
                            .delete(&name)
                            .map(|_| ())
                            .map_err(|error| ModelError::host(error.message()))
                    });
                Model::update(state, Intent::CandleDeleted(result));
            }
            Persistence::SaveFootprint => state.footprint_presets.save(&crate::store_home::path(
                quantick_stores::footprint_presets::PRESETS_FILE,
            )),
        }
    }
}

#[cfg(test)]
#[path = "../surfaces/chart_settings/tests/mod.rs"]
mod view_tests;
