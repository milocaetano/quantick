//! Chart settings decisions shared by the desktop and other adapters, and
//! `chart.settings.set`, which reaches the same owner the double click, the
//! toolbar and the menus reach ([`crate::chart::ChartPort::apply_chart_settings`]).
use crate::call::{journal_answer, parse};
use quantick_chart::pane_style::{StyleEditor, StyleSurface, StyleTarget};
use quantick_chart::style::{CandlePreset, ChartStyle};
use quantick_control::error::{ControlError, codes};
use quantick_control::wire::{ActorContext, WireU64};
use quantick_control::{id::ErrorCode, registry::RegistryError};
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::chart::MODULE_ID;
use quantick_control_wire::chart_settings::{
    CHART_SETTINGS, CHART_SETTINGS_EVENT_KIND, ChartSettingsInput, ChartSettingsResult,
    ChartSettingsTab, ChartSettingsTarget, style_wire,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

use crate::JournalAccess;
use crate::lend::lent_host;
use quantick_control_host::actions::ActionRegistry;
use quantick_stores::candle_presets::PresetError;
use quantick_stores::candle_settings::CandleSettings;
use quantick_stores::chart_style::StyleFile;

#[derive(Default)]
pub struct ChartSettingsSession {
    pub open: bool,
    pub tab: ChartSettingsTab,
    pub editor: StyleEditor,
}
impl ChartSettingsSession {
    pub fn open(
        &mut self,
        tab: ChartSettingsTab,
        target: Option<StyleTarget>,
        style: ChartStyle,
        candles: &mut CandleSettings,
    ) {
        if target.is_some_and(|target| self.editor.pin(target)) {
            candles.end();
        }
        self.open = true;
        self.tab = tab;
        candles.begin(style);
    }
    pub fn close(&mut self, candles: &mut CandleSettings) {
        self.open = false;
        self.editor.last_target = self.editor.target.or(self.editor.last_target);
        self.editor.target = None;
        self.editor.stale = false;
        candles.end();
    }
}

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

pub fn require_editor(available: bool) -> Result<(), PresetError> {
    available.then_some(()).ok_or(PresetError::Refused(
        "the editor's chart source changed; reopen settings on a live pane",
    ))
}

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

/// The chart look's owner: the settings window and its candle presets the
/// double click, the toolbar and the menus reach, the layer switches the
/// pane's menu flips, and each market's price-tag progress. The shared style
/// the grid lives in is read through [`crate::chart::ChartPort::chart_style`].
pub trait ChartStyleOwner {
    /// Inspect (`None`) or persist the addressed chart's drawing autosave
    /// preference. Returns the effective value and whether it changed.
    /// The owner validates the pane and shares the setting across its scope.
    fn drawing_autosave(
        &mut self,
        _tab_id: u64,
        _pane_id: u64,
        _on: Option<bool>,
    ) -> Result<(bool, bool), ControlError> {
        Err(ControlError::invalid_request(
            "drawing autosave is unavailable",
        ))
    }
    /// Apply `input` the way the window's own controls do.
    ///
    /// # Errors
    /// A preset the store refuses.
    fn apply_chart_settings(
        &mut self,
        input: ChartSettingsInput,
    ) -> Result<ChartSettingsResult, PresetError>;
    /// Switch the registered layer `layer_id` of pane `pane_id` on tab
    /// `tab_id` the way the pane's menu does. The call has read the layer
    /// through [`crate::layers::chart_layer`] first, so an address that no
    /// longer resolves switches nothing.
    fn switch_chart_layer(&mut self, tab_id: u64, pane_id: u64, layer_id: &str, visible: bool);
    /// Carry out `choice` on pane `pane_id` of tab `tab_id` the way a click
    /// on its menu row does (`quantick_ui_model::pane_menu_apply::apply_menu`).
    ///
    /// # Errors
    /// An address that names nothing.
    fn invoke_pane_menu(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        choice: quantick_chart_interaction::pane::MenuIntent,
    ) -> Result<(), ControlError>;
}

lent_host! {
    /// The window lends its [`ChartStyleOwner`] for one call.
    pub trait ChartStyleHost {
        fn style_owner(&mut self) -> Box<dyn ChartStyleOwner + '_>;
    }
    impl From;
}

/// The refusal a [`ChartStyleOwner`] call gets when its address names
/// nothing: an unknown tab first, then a pane `held` says is not on the tab
/// at the position the directory resolved.
///
/// # Errors
/// An unknown tab, or a pane not on that tab.
pub fn require_pane<D: crate::TabDirectory + ?Sized>(
    tabs: &D,
    tab: u64,
    pane: u64,
    held: impl FnOnce(usize, u64) -> bool,
) -> Result<(), ControlError> {
    let index = crate::tab_index(tabs, Some(WireU64::new(tab)))?;
    held(index, pane).then_some(()).ok_or_else(|| {
        ControlError::invalid_request("the call names an unknown pane on the requested tab")
    })
}

/// Dock `chart.settings.set`.
///
/// # Errors
/// A capability already docked.
pub fn register<H: ChartStyleHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<ChartSettingsInput, ChartSettingsResult>(&CHART_SETTINGS),
        set,
    )
}

fn set<H: ChartStyleHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: ChartSettingsInput = parse(input)?;
    let result = host
        .style_owner()
        .apply_chart_settings(input)
        .map_err(preset_error)?;
    journal_answer(
        access,
        actor,
        MODULE_ID,
        CHART_SETTINGS_EVENT_KIND,
        Some("chart_settings"),
        &result,
    )
}

/// A refusal is the caller's to fix; a failed write is the disk's, nothing
/// changed, and the same call may succeed later.
fn preset_error(error: PresetError) -> ControlError {
    match error {
        PresetError::Refused(reason) => ControlError::invalid_request(reason),
        PresetError::NotWritten(_) => {
            let code = crate::ids::static_id(ErrorCode::new(codes::CAPABILITY_UNAVAILABLE));
            let mut refused = ControlError::new(code, error.message(), true);
            refused.context.details = Some(json!({ "reason": "presets_not_written" }));
            refused
        }
    }
}

pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "appearance.dialog.toggle",
        title: "Open the chart settings on the Candles tab — candles, canvas, grid",
        reach: "Settings window, a double click on a candle",
        keys: &[(Source::MenuEntry, "Appearance…")],
        mapping: Mapping::Capabilities(&["chart.settings.set"]),
    },
    UiBehaviour {
        id: "appearance.candle_presets",
        title: "Apply, save, delete or reset a candle preset",
        reach: "the chart settings window's Candles tab",
        keys: &[(
            Source::Authored,
            "the Candles tab's preset row, save field and Reset are widgets, not registry entries",
        )],
        mapping: Mapping::Capabilities(&["chart.settings.set"]),
    },
    UiBehaviour {
        id: "chart.drawings.autosave.set",
        title: "Save drawing changes independently of workspace configuration",
        reach: "Save drawing checkbox in the chart context menu",
        keys: &[(
            Source::Authored,
            "the chart menu's SetDrawingAutosave intent",
        )],
        mapping: Mapping::Capabilities(&["chart.drawings.autosave.set"]),
    },
    UiBehaviour {
        id: "layer.footprint.settings.open",
        title: "Open the footprint's settings window",
        reach: "right-click the capsule's footprint glyph; the pane's footprint menu",
        keys: &[(
            Source::Authored,
            "a capsule glyph's right click and the pane menu's entry, not entries in the toolbar's action enum",
        )],
        mapping: Mapping::Capabilities(&["chart.settings.set"]),
    },
];

#[cfg(test)]
mod tests;
