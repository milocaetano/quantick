//! `chart.settings.set`, which reaches the same owner the double click, the
//! toolbar and the menus reach ([`ChartStyleOwner::apply_chart_settings`]).
//!
//! The chart style family: this call, the layer switch (`crate::layers`),
//! the pane menu's rows (`crate::pane_menu`) and Save drawing
//! (`crate::drawing_autosave`) are `Call`s bound `H: Lend<ChartLook>`.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control::error::{ControlError, codes};
use quantick_control::wire::WireU64;
use quantick_control::{id::ErrorCode, registry::RegistryError};
use quantick_control_wire::chart_settings::{
    CHART_SETTINGS, CHART_SETTINGS_EVENT_KIND, ChartSettingsInput, ChartSettingsResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

use crate::JournalAccess;
use quantick_control_host::actions::ActionRegistry;
use quantick_stores::candle_presets::PresetError;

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

/// The chart style family: every call borrows the window's
/// [`ChartStyleOwner`] for its length.
pub struct ChartLook;

impl Family for ChartLook {
    type Lent<'a> = Box<dyn ChartStyleOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: ChartStyleOwner + 'a> From<T> for Box<dyn ChartStyleOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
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
pub fn register<H: Lend<ChartLook> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<ChartSettingsInput, _, _>(registry)
}

impl<H: Lend<ChartLook> + ?Sized> Call<H> for ChartSettingsInput {
    type Input = Self;
    type Answer = ChartSettingsResult;
    const SPEC: CallSpec = CallSpec::journaled(CHART_SETTINGS, CHART_SETTINGS_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ChartSettingsResult, ControlError> {
        Lend::<ChartLook>::lend(host)
            .apply_chart_settings(input)
            .map_err(preset_error)
    }

    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "chart_settings": answer })
    }
}

/// A refusal is the caller's to fix; a failed write is the disk's, nothing
/// changed, and the same call may succeed later.
fn preset_error(error: PresetError) -> ControlError {
    match error {
        PresetError::Refused(reason) => ControlError::invalid_request(reason),
        PresetError::NotWritten(_) => {
            let code = quantick_control_wire::held::static_id(ErrorCode::new(
                codes::CAPABILITY_UNAVAILABLE,
            ));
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
