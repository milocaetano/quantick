//! The Settings window's rows as an owner port: what they read and what each
//! asks of the window.
//!
//! The window's rows and `settings.set` settle through the same
//! [`SettingsOwner::settle`], so a named call and a click cannot disagree.
//! Rate class: a human or an agent changing a setting. Never per trade.

use quantick_control::error::ControlError;
use quantick_control_wire::settings_sections::{
    SWITCH_BEHAVIOURS, SettingsAct, SettingsReadings, SettingsSection,
};
use quantick_engine::civil::TzOffset;
use quantick_operability::registry::{flatten, total};
use quantick_operability::{Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SETTINGS_OPEN_CAPABILITY_ID: &str = "settings.open";
pub const SETTINGS_SET_CAPABILITY_ID: &str = "settings.set";
pub const APPEARANCE_OPEN_CAPABILITY_ID: &str = "settings.appearance.open";

/// Open the Settings window.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsOpenInput {
    /// The section to show. Left out, Display. `agent_access` is
    /// refused to a connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<SettingsSection>,
}

/// The section now on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct SettingsOpenResult {
    pub section: SettingsSection,
}

/// The owner of every value a Settings row shows.
pub trait SettingsOwner {
    fn readings(&self) -> SettingsReadings;
    /// Carry out one act, as the row's click does.
    fn settle(&mut self, act: SettingsAct);
}

/// The offset `minutes` names, when the Timezone row offers it.
///
/// # Errors
/// An offset the row does not list, as an invalid request.
pub fn offered_zone(minutes: i32) -> Result<TzOffset, ControlError> {
    let zone = TzOffset::new(minutes);
    if TzOffset::ALL.contains(&zone) {
        return Ok(zone);
    }
    Err(ControlError::invalid_request(format!(
        "{minutes} is not an offset the Timezone row offers; it lists the standard zones \
         from -720 to 840 minutes east of UTC"
    )))
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &flatten::<{ total(PARTS) }>(PARTS);
const PARTS: &[&[UiBehaviour]] = &[SWITCH_BEHAVIOURS, WINDOW];

/// The doors into Settings and the rows that are not switches.
const WINDOW: &[UiBehaviour] = &[
    UiBehaviour {
        id: "settings.open",
        title: "Open the Settings window on a section",
        keys: &[
            (Source::Hotkey, "SETTINGS_SHORTCUT"),
            (Source::MenuEntry, "Settings…"),
        ],
        mapping: Mapping::Capabilities(&["settings.open"]),
    },
    UiBehaviour {
        id: "control.access.open",
        title: "Open the local agent access panel",
        keys: &[
            (Source::MenuEntry, "Manage clients…"),
            (Source::MenuEntry, "Local agent access"),
        ],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::Authority,
            reason: "the panel is where the trader grants and revokes an operator's access. A \
             capability that opened it would let a connection widen its own authority, which \
             `docs/control-plane/observer-threat-model.md` exists to prevent",
        },
    },
    UiBehaviour {
        id: "view.timezone.set",
        title: "Change the timezone the time axis is labelled in",
        keys: &[(Source::MenuEntry, "Timezone")],
        mapping: Mapping::Capabilities(&["settings.set"]),
    },
];
