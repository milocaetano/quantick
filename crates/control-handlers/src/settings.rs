//! The Settings window's rows as an owner port: what they read and what each
//! asks of the window.
//!
//! The window's rows and `settings.set` settle through the same
//! [`SettingsOwner::settle`], so a named call and a click cannot disagree.
//! Rate class: a human or an agent changing a setting. Never per trade.

use quantick_control::error::ControlError;
use quantick_control_wire::settings_sections::SettingsSection;
use quantick_engine::civil::TzOffset;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_stores::appearance::Builtin;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SETTINGS_OPEN_CAPABILITY_ID: &str = "settings.open";
pub const SETTINGS_SET_CAPABILITY_ID: &str = "settings.set";

/// Open the Settings window.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsOpenInput {
    /// The section to show. Left out, Display. `agent_access` is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<SettingsSection>,
}

/// The section now on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct SettingsOpenResult {
    pub section: SettingsSection,
}

/// Change Settings rows; each field left out stays as it is, and `{}` reads.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsSetInput {
    /// Minutes east of UTC, one of the offsets the Timezone row lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone_offset_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perf_readings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progressive_history: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue_lead_in: Option<bool>,
}

/// What the Settings rows show after the call.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct SettingsResult {
    pub timezone_offset_minutes: i32,
    pub timezone_label: String,
    /// The bundled theme's key, or `custom`.
    pub theme: String,
    pub perf_readings: bool,
    pub progressive_history: bool,
    pub venue_lead_in: bool,
    pub record_deals: bool,
}

/// What a Settings row asks the window to do, for the rows a connection may
/// settle too. The Agent access rows widen a connection's own authority, so
/// they are not acts here: only the window's own draw carries them out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingsAct {
    OpenAppearance,
    Theme(Builtin),
    Timezone(TzOffset),
    PerfReadings(bool),
    ProgressiveHistory(bool),
    VenueLeadIn(bool),
    RecordDeals(bool),
}

/// Why an act did not land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettleError {
    /// The theme could not be applied, in the words its menu shows.
    Theme(String),
}

impl From<SettleError> for ControlError {
    fn from(error: SettleError) -> Self {
        match error {
            SettleError::Theme(message) => Self::invalid_request(message),
        }
    }
}

/// The values the rows show, read from their owners.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SettingsReadings {
    pub timezone: TzOffset,
    /// The bundled theme in use; `None` when a custom one is.
    pub theme: Option<Builtin>,
    pub show_perf: bool,
    pub progressive_history: bool,
    pub venue_lead_in: bool,
    pub record_deals: bool,
}

/// The owner of every value a Settings row shows.
pub trait SettingsOwner {
    fn readings(&self) -> SettingsReadings;
    /// Carry out one act, as the row's click does.
    ///
    /// # Errors
    /// Why the act did not land; a refused act changed nothing.
    fn settle(&mut self, act: SettingsAct) -> Result<(), SettleError>;
}

impl From<SettingsReadings> for SettingsResult {
    fn from(readings: SettingsReadings) -> Self {
        Self {
            timezone_offset_minutes: readings.timezone.minutes(),
            timezone_label: readings.timezone.label(),
            theme: readings.theme.map_or("custom", Builtin::key).to_owned(),
            perf_readings: readings.show_perf,
            progressive_history: readings.progressive_history,
            venue_lead_in: readings.venue_lead_in,
            record_deals: readings.record_deals,
        }
    }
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
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "history.progressive.toggle",
        title: "Build venue history backwards a week at a time, or in one request",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Progressive venue history")],
        mapping: Mapping::Capabilities(&["settings.set"]),
    },
    UiBehaviour {
        id: "history.venue_lead_in.toggle",
        title: "Put venue minute candles in front of bars cut by trades",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Venue candles on charts cut by trades")],
        mapping: Mapping::Capabilities(&["settings.set"]),
    },
    UiBehaviour {
        id: "settings.open",
        title: "Open the Settings window on a section",
        reach: "window menu, Ctrl+Comma, the status-bar clock; the Agent on pill opens the \
                section a call is refused",
        keys: &[
            (Source::Hotkey, "SETTINGS_SHORTCUT"),
            (Source::MenuEntry, "Settings…"),
        ],
        mapping: Mapping::Capabilities(&["settings.open"]),
    },
    UiBehaviour {
        id: "control.access.open",
        title: "Open the local agent access panel",
        reach: "Settings, Agent access, Manage clients…",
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
        id: "view.perf_readings.toggle",
        title: "Show fps, frame time and trade count on the status bar",
        reach: "Settings window",
        keys: &[(Source::MenuEntry, "Perf readings")],
        mapping: Mapping::Capabilities(&["settings.set"]),
    },
    UiBehaviour {
        id: "view.timezone.set",
        title: "Change the timezone the time axis is labelled in",
        reach: "Settings window, Timezone",
        keys: &[(Source::MenuEntry, "Timezone")],
        mapping: Mapping::Capabilities(&["settings.set"]),
    },
];
