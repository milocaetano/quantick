//! Headless chart-settings host operations over the workspace's tabs and
//! persistence stores.
use std::path::PathBuf;

use quantick_appearance::Appearance;
use quantick_chart::health_summary::emit_style_changed;
use quantick_chart::pane_style::{ChartSurface, StyleSurface, StyleTarget};
use quantick_chart::style::{CandlePreset, ChartStyle};
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_wire::chart_settings::{ChartSettingsInput, ChartSettingsResult};
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::candle_presets::PresetError;
use quantick_stores::candle_settings::{CandleSettings, ChartSettingsTab};
use quantick_ui_model::Model as _;
use quantick_ui_model::chart_settings as settings;
use quantick_ui_model::chart_settings::{Intent, Model, Persistence, State};
use quantick_ui_model::error::ModelError;
use quantick_workspace::arrangement::Arrangement;

/// Borrowed workspace owners for chart-settings commands and editor actions.
pub struct ChartSettingsHost<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub style: &'a mut ChartStyle,
    pub appearance: &'a Appearance,
    pub style_revision: &'a mut u64,
    pub state: &'a mut State,
    pub path: fn(&str) -> PathBuf,
}

pub(crate) fn pane_surface<S: TabShell>(pane: &S::Pane) -> ChartSurface {
    ChartSurface::pane(
        pane.orderflow
            .as_ref()
            .map(|view| view.settings_panel.lights_on()),
    )
}

fn target_pane<S: TabShell>(
    tabs: &mut Arrangement<Tab<S>>,
    target: StyleTarget,
) -> Result<&mut S::Pane, PresetError> {
    tabs.by_id_mut(target.tab_id)
        .and_then(|tab| Some(tab.pane_mut(tab.stack().side_of(target.pane_id)?)))
        .ok_or(PresetError::Refused(
            "the addressed chart pane no longer exists; open settings on a live pane",
        ))
}

impl<S: TabShell> ChartSettingsHost<'_, S> {
    fn focused_target(&self) -> StyleTarget {
        let tab = &self.tabs[self.tabs.active_index()];
        StyleTarget {
            tab_id: self.tabs.active_id(),
            pane_id: tab.focused_pane().id,
        }
    }

    /// Apply a UI result only to the editor's still-live pinned target.
    pub fn apply_editor_style(&mut self, style: ChartStyle) -> Result<(), PresetError> {
        let editor = &mut self.state.editor;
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

    /// Apply one control-plane chart-settings command against the addressed or
    /// focused pane.
    pub fn chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError> {
        initialize(self.state, self.path);
        let focused = self.focused_target();
        let state = &mut *self.state;
        let target = state.editor.resolve(settings::requested(&input), focused);
        let theme = self.appearance.resolved();
        let pane = target_pane(self.tabs, target);
        let addressed = pane.as_deref().ok();
        let context = addressed.map(|pane| pane.presentation.candles.context());
        let available = state.editor.observe(target, context);
        let current = settings::addressed_style(
            &input,
            addressed.map(|pane| {
                pane.presentation.candles.resolve_surface(
                    self.style,
                    theme,
                    pane_surface::<S>(pane),
                )
            }),
            available,
        );
        let surface = StyleSurface::new(
            theme,
            addressed.map_or(ChartSurface::Paper, pane_surface::<S>),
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
            emit_style_changed(&style, *self.style_revision, applied.preset);
        }
        Ok(applied.result)
    }

    /// Emit the style-changed trace for the editor's active target.
    pub fn log_editor_style(&mut self, preset: Option<CandlePreset>) {
        let theme = self.appearance.resolved();
        let editor = &self.state.editor;
        if let Some(target) = editor.target.or(editor.last_target)
            && let Ok(pane) = target_pane(self.tabs, target)
        {
            let style = pane.presentation.candles.resolve_surface(
                self.style,
                theme,
                pane_surface::<S>(pane),
            );
            emit_style_changed(&style, *self.style_revision, preset);
        }
    }

    /// Open the chart-settings dialog pinned to `requested` (or the focused pane).
    pub fn open_target_settings(&mut self, tab: ChartSettingsTab, requested: Option<StyleTarget>) {
        initialize(self.state, self.path);
        let target = requested.unwrap_or_else(|| self.focused_target());
        let theme = self.appearance.resolved();
        if let Ok(pane) = target_pane(self.tabs, target) {
            let style = pane.presentation.candles.resolve_surface(
                self.style,
                theme,
                pane_surface::<S>(pane),
            );
            let state = &mut *self.state;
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
}

/// Resolve the editor and focused panes before drawing chart settings,
/// updating target liveness and the human-readable target label.
pub fn prepare_target<'a, S: TabShell>(
    state: &mut State,
    tabs: &'a Arrangement<Tab<S>>,
    focused_side: PaneSide,
    path: fn(&str) -> PathBuf,
) -> (&'a S::Pane, &'a S::Pane, Option<StyleTarget>) {
    initialize(state, path);
    let pinned = state.editor.target;
    let target_tab = pinned.and_then(|target| tabs.by_id(target.tab_id));
    let target_pane = target_tab
        .zip(pinned)
        .and_then(|(tab, target)| Some(tab.pane(tab.stack().side_of(target.pane_id)?)));
    let context = target_pane.map(|pane| pane.presentation.candles.context());
    if let Some(target) = pinned {
        state.editor.observe(target, context);
    }
    let focused_tab = &tabs[tabs.active_index()];
    let focused_pane = focused_tab.pane(focused_side);
    let editor_pane = target_pane.unwrap_or(focused_pane);
    let editor_tab = target_tab.unwrap_or(focused_tab);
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
    (editor_pane, focused_pane, pinned)
}

/// Pin a newly opened settings dialog to `editor_pane` after the draw pass.
pub fn complete<S: TabShell>(
    state: &mut State,
    pinned: Option<StyleTarget>,
    active_tab: u64,
    editor_pane: &S::Pane,
) {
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
pub fn initialize(state: &mut State, path: fn(&str) -> PathBuf) {
    if !state.loaded {
        crate::workspace_bundle::reload_chart_settings(state, path);
    }
}

fn on_candles<T>(
    state: &mut State,
    write: impl FnOnce(&mut CandleSettings) -> Result<T, PresetError>,
) -> Result<(), ModelError> {
    let candles = state.candles.as_mut();
    let candles = candles.ok_or_else(|| ModelError::host("Settings presets are not loaded"))?;
    write(candles)
        .map(drop)
        .map_err(|error| ModelError::host(error.message()))
}

/// Flush pending candle/footprint preset persistence requests.
pub fn persist(state: &mut State, requests: Vec<Persistence>, path: fn(&str) -> PathBuf) {
    for request in requests {
        match request {
            Persistence::SaveCandle { name, style } => {
                let result = on_candles(state, |candles| candles.save(&name, style));
                Model::update(state, Intent::CandleSaved { name, result });
            }
            Persistence::DeleteCandle(name) => {
                let result = on_candles(state, |candles| candles.delete(&name));
                Model::update(state, Intent::CandleDeleted(result));
            }
            Persistence::SaveFootprint => {
                let file = path(quantick_stores::footprint_presets::PRESETS_FILE);
                let _ = state.footprint_presets.save(&file);
            }
        }
    }
}
