//! Chart settings presentation transitions. Stores and sessions retain domain authority;
//! the host supplies loaded stores and executes persistence requests.
use crate::Model as _;
use crate::error::ModelError;
use quantick_chart::{
    pane_style::{StyleSurface, StyleTarget},
    style::{CandlePreset, ChartStyle},
};
use quantick_control::wire::WireU64;
use quantick_control_wire::chart_settings::{
    ChartSettingsInput, ChartSettingsResult, ChartSettingsTarget, style_wire,
};
use quantick_stores::{
    candle_presets::PresetError,
    candle_settings::{CandleSettings, ChartSettingsSession, ChartSettingsTab},
    chart_style::StyleFile,
    footprint_config::FootprintConfig,
    footprint_presets::PresetStore,
};

pub const STYLE_LOG_DEBOUNCE_MS: u64 = 350;

#[derive(Default)]
pub struct State {
    pub session: ChartSettingsSession,
    pub candles: Option<CandleSettings>,
    pub footprint_presets: PresetStore,
    pub loaded: bool,
    pub target_label: String,
    pub candle_name: String,
    pub candle_refusal: Option<String>,
    /// The saved look whose Delete waits for its answer.
    pub deleting_candle: Option<String>,
    pub footprint_name: String,
    pub footprint_full: bool,
    pub candle_rows: Vec<String>,
    pub footprint_rows: Vec<String>,
    pub matching_candle: Option<String>,
    pub builtin_candle: Option<CandlePreset>,
    pub matching_footprint: Vec<bool>,
    pub reset: Option<ChartStyle>,
    pub style: ChartStyle,
    pub footprint: FootprintConfig,
    pub footprint_target: String,
    pub footprint_customized: bool,
    log_pending: bool,
    last_change: Option<u64>,
    pending_preset: Option<CandlePreset>,
}
impl std::ops::Deref for State {
    type Target = ChartSettingsSession;
    fn deref(&self) -> &Self::Target {
        &self.session
    }
}
impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}
impl State {
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn is_open_on(&self, tab: ChartSettingsTab) -> bool {
        self.open && self.tab == tab
    }
    pub fn can_save_candle(&self) -> bool {
        self.loaded && !self.candle_name.trim().is_empty()
    }
    pub fn can_save_footprint(&self) -> bool {
        self.loaded && !self.footprint_name.trim().is_empty()
    }
    fn project(&mut self) {
        self.builtin_candle = CandlePreset::detect(&self.style.candles);
        if let Some(candles) = &self.candles {
            self.candle_rows = candles.custom_names();
            self.matching_candle = candles.matching(&self.style);
            self.reset = candles.reset(&self.style);
        }
        self.footprint_rows = self.footprint_presets.names().map(str::to_owned).collect();
        self.matching_footprint = self
            .footprint_rows
            .iter()
            .map(|name| self.footprint_presets.get(name) == Some(&self.footprint))
            .collect();
    }
    pub fn close(&mut self) {
        Model::update(self, Intent::Close);
    }
}

pub enum Intent {
    Loaded {
        candles: CandleSettings,
        footprint: PresetStore,
    },
    Open {
        tab: ChartSettingsTab,
        target: Option<StyleTarget>,
        style: ChartStyle,
    },
    OpenCurrent {
        tab: ChartSettingsTab,
        target: StyleTarget,
    },
    Close,
    SelectTab(ChartSettingsTab),
    Refresh {
        style: ChartStyle,
        footprint: FootprintConfig,
        target: String,
        customized: bool,
    },
    StoresChanged,
    SessionChanged(Option<ChartStyle>),
    CandleName(String),
    FootprintName(String),
    SelectCandle(String, u64),
    ResetCandles(u64),
    EditStyle(ChartStyle, Option<CandlePreset>, u64),
    SaveCandle,
    /// A saved look's Delete asks first; `None` keeps it.
    AskDeleteCandle(Option<String>),
    DeleteCandle(String),
    CandleSaved {
        name: String,
        result: Result<(), ModelError>,
    },
    CandleDeleted(Result<(), ModelError>),
    SelectFootprint(String),
    EditFootprint(FootprintConfig),
    ResetFootprint,
    SaveFootprint,
    DeleteFootprint(String),
    Tick(u64),
}
#[derive(Debug, PartialEq)]
pub enum Persistence {
    SaveCandle { name: String, style: ChartStyle },
    DeleteCandle(String),
    SaveFootprint,
}
#[derive(Debug, PartialEq)]
pub enum FootprintChange {
    Applied(Box<FootprintConfig>),
    ResetToDefault,
}
#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub style: Option<ChartStyle>,
    pub footprint: Option<FootprintChange>,
    pub log: Option<Option<CandlePreset>>,
    pub persistence: Vec<Persistence>,
}
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        let mut effects = Effects::default();
        match intent {
            Intent::Loaded { candles, footprint } => {
                state.candles = Some(candles);
                state.footprint_presets = footprint;
                state.loaded = true;
                state.project();
            }
            Intent::OpenCurrent { tab, target } => {
                return Self::update(
                    state,
                    Intent::Open {
                        tab,
                        target: state.editor.target.is_none().then_some(target),
                        style: state.style,
                    },
                );
            }
            Intent::Open { tab, target, style } => {
                if let Some(candles) = &mut state.candles {
                    state.session.open(tab, target, style, candles);
                    state.style = style;
                    state.project();
                }
            }
            Intent::Close => {
                if let Some(candles) = &mut state.candles {
                    state.session.close(candles);
                }
                state.candle_refusal = None;
                state.deleting_candle = None;
                state.project();
            }
            Intent::SelectTab(tab) => {
                state.session.tab = tab;
                state.deleting_candle = None;
            }
            Intent::Refresh {
                style,
                footprint,
                target,
                customized,
            } => {
                if state.style != style
                    || state.footprint != footprint
                    || state.footprint_target != target
                    || state.footprint_customized != customized
                {
                    state.style = style;
                    state.footprint = footprint;
                    state.footprint_target = target;
                    state.footprint_customized = customized;
                    state.project();
                }
            }
            Intent::StoresChanged => state.project(),
            Intent::SessionChanged(style) => {
                if let Some(style) = style {
                    state.style = style;
                }
                if !state.open {
                    state.candle_refusal = None;
                }
                state.project();
            }
            Intent::CandleName(name) => {
                state.candle_name = name;
                state.candle_refusal = None;
            }
            Intent::FootprintName(name) => {
                state.footprint_name = name;
                state.footprint_full = false;
            }
            Intent::SelectCandle(name, now) => {
                if let Some((style, preset)) = state
                    .candles
                    .as_ref()
                    .and_then(|candles| candles.apply(&name, &state.style))
                {
                    return Self::update(state, Intent::EditStyle(style, preset, now));
                }
            }
            Intent::ResetCandles(now) => {
                if let Some(style) = state.reset {
                    return Self::update(state, Intent::EditStyle(style, None, now));
                }
            }
            Intent::EditStyle(style, preset, now) => {
                if style != state.style {
                    state.style = style;
                    state.candle_refusal = None;
                    state.log_pending = true;
                    state.last_change = Some(now);
                    state.pending_preset = preset;
                    state.project();
                    effects.style = Some(style);
                }
            }
            Intent::SaveCandle => {
                if state.can_save_candle() {
                    effects.persistence.push(Persistence::SaveCandle {
                        name: state.candle_name.clone(),
                        style: state.style,
                    });
                }
            }
            Intent::AskDeleteCandle(name) => state.deleting_candle = name,
            Intent::DeleteCandle(name) => {
                state.deleting_candle = None;
                effects.persistence.push(Persistence::DeleteCandle(name));
            }
            Intent::CandleSaved { name, result } => {
                state.candle_refusal = result.err().map(|error| error.to_string());
                if state.candle_refusal.is_none() && state.candle_name == name {
                    state.candle_name.clear();
                }
                state.project();
            }
            Intent::CandleDeleted(result) => {
                state.candle_refusal = result.err().map(|error| error.to_string());
                state.project();
            }
            Intent::SelectFootprint(name) => {
                if let Some(config) = state.footprint_presets.get(&name).cloned() {
                    return Self::update(state, Intent::EditFootprint(config));
                }
            }
            Intent::EditFootprint(config) => {
                if state.footprint != config {
                    state.footprint = config.clone();
                    state.project();
                    effects.footprint = Some(FootprintChange::Applied(Box::new(config)));
                }
            }
            Intent::ResetFootprint => effects.footprint = Some(FootprintChange::ResetToDefault),
            Intent::SaveFootprint => {
                if state.loaded
                    && state
                        .footprint_presets
                        .insert(&state.footprint_name, &state.footprint)
                {
                    state.footprint_name.clear();
                    state.footprint_full = false;
                    state.project();
                    effects.persistence.push(Persistence::SaveFootprint);
                } else {
                    state.footprint_full = state.footprint_presets.is_full();
                }
            }
            Intent::DeleteFootprint(name) => {
                if state.footprint_presets.remove(&name) {
                    state.project();
                    effects.persistence.push(Persistence::SaveFootprint);
                }
            }
            Intent::Tick(now) => {
                state.footprint_full = false;
                if state.log_pending
                    && (!state.open
                        || state.last_change.is_some_and(|changed| {
                            now.saturating_sub(changed) >= STYLE_LOG_DEBOUNCE_MS
                        }))
                {
                    state.log_pending = false;
                    effects.log = Some(state.pending_preset.take());
                }
            }
        }
        effects
    }
}

/// The pane target requested by a chart-settings input, if any.
pub fn requested(input: &ChartSettingsInput) -> Option<StyleTarget> {
    match input {
        ChartSettingsInput::Open { target, .. }
        | ChartSettingsInput::ApplyCandlePreset { target, .. }
        | ChartSettingsInput::SaveCandlePreset { target, .. }
        | ChartSettingsInput::ResetCandles { target }
        | ChartSettingsInput::Inspect { target }
        | ChartSettingsInput::UpdateCandles { target, .. } => target.map(|target| StyleTarget {
            tab_id: target.tab_id.0,
            pane_id: target.pane_id.0,
        }),
        ChartSettingsInput::Close | ChartSettingsInput::DeleteCandlePreset { .. } => None,
    }
}

/// Outcome of applying a [`ChartSettingsInput`] against a settings session and preset store.
pub struct Applied {
    pub result: ChartSettingsResult,
    pub style: Option<ChartStyle>,
    pub preset: Option<CandlePreset>,
}

/// Only an explicit open may rebind a retired editor sitting to a new source.
pub fn addressed_style(
    input: &ChartSettingsInput,
    current: Option<ChartStyle>,
    available: bool,
) -> Option<ChartStyle> {
    current.filter(|_| available || matches!(input, ChartSettingsInput::Open { .. }))
}

/// Refuse edits when the editor's chart source has changed since opening.
pub fn require_editor(available: bool) -> Result<(), PresetError> {
    available.then_some(()).ok_or(PresetError::Refused(
        "the editor's chart source changed; reopen settings on a live pane",
    ))
}

/// Apply one [`ChartSettingsInput`] to `session` and `candles`.
pub fn apply(
    session: &mut ChartSettingsSession,
    candles: &mut CandleSettings,
    input: ChartSettingsInput,
    target: Option<StyleTarget>,
    current: Option<ChartStyle>,
    surface: StyleSurface<'_>,
) -> Result<Applied, PresetError> {
    let window_before = (session.open, session.tab, session.editor.target);
    let mut look = current;
    let mut list_changed = false;
    let mut preset = None;
    let required = || {
        current.ok_or(PresetError::Refused(
            "the addressed chart pane no longer exists; open settings on a live pane",
        ))
    };
    match input {
        ChartSettingsInput::Open { tab, .. } => session.open(tab, target, required()?, candles),
        ChartSettingsInput::Close => session.close(candles),
        ChartSettingsInput::ApplyCandlePreset { name, .. } => {
            let (style, selected) =
                candles
                    .apply(&name, &required()?)
                    .ok_or(PresetError::Refused(
                        "no built-in or saved candle preset has that name",
                    ))?;
            look = Some(style);
            preset = selected;
        }
        ChartSettingsInput::SaveCandlePreset { name, .. } => {
            let current = required()?;
            let before = candles.saved(&name);
            candles.save(&name, current)?;
            list_changed = before != Some(current.snapshot());
        }
        ChartSettingsInput::DeleteCandlePreset { name } => {
            if CandlePreset::from_name(&name).is_some() {
                return Err(PresetError::Refused("built-in presets cannot be deleted"));
            }
            list_changed = candles.delete(&name)?;
        }
        ChartSettingsInput::ResetCandles { .. } => {
            if !session.open || session.editor.target != target || !candles.in_sitting() {
                return Err(PresetError::Refused(
                    "reset requires the editor to be open on that same chart pane",
                ));
            }
            look = Some(candles.reset(&required()?).unwrap_or(required()?));
        }
        ChartSettingsInput::Inspect { .. } => {
            required()?;
        }
        ChartSettingsInput::UpdateCandles { style, .. } => {
            let stored = required()?;
            let file = style_wire::decode(style).map_err(PresetError::Refused)?;
            if !file.valid() {
                return Err(PresetError::Refused(
                    "chart style values must be finite and within the documented bounds",
                ));
            }
            let edited: ChartStyle = file.into();
            if let Some(refusal) = edited.theme_owned_edit(&stored, &surface.resolve(stored)) {
                return Err(PresetError::Refused(refusal));
            }
            look = Some(edited);
        }
    }
    let look = look.map(|style| surface.resolve(style));
    let changed = look != current;
    let result = ChartSettingsResult {
        open: session.open,
        tab: session.tab,
        target: target.map(|target| ChartSettingsTarget {
            tab_id: WireU64(target.tab_id),
            pane_id: WireU64(target.pane_id),
        }),
        effective_style: look.map(|style| style_wire::encode(&StyleFile::from(&style))),
        candle_preset: look.and_then(|style| candles.matching(&style)),
        built_in_presets: CandlePreset::ALL
            .iter()
            .map(|preset| preset.label().to_owned())
            .collect(),
        custom_presets: candles.custom_names(),
        changed: changed
            || list_changed
            || window_before != (session.open, session.tab, session.editor.target),
    };
    Ok(Applied {
        result,
        style: if changed { look } else { None },
        preset,
    })
}

#[cfg(test)]
#[path = "chart_settings/apply_tests.rs"]
mod apply_tests;
#[cfg(test)]
#[path = "chart_settings/tests.rs"]
mod tests;
