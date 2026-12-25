//! The Settings window as data: its sections and the rows each one holds.
//!
//! The app paints this
//! table and carries out what a row asks; nothing here knows a pixel.
//!
//! An on/off switch is one row of `setting_switches!`: the page,
//! `settings.set`, its answer, the saved desk and the behaviour matrix all go
//! over the rows. The owner that acts on a switch reads it from
//! [`SwitchValues`].

use quantick_engine::civil::TzOffset;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_stores::appearance::Builtin;
use quantick_stores::candle_settings::ChartSettingsTab;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::window_menu::{PROGRESSIVE_HISTORY_HOVER, VENUE_LEAD_IN_HOVER};

/// One section of the Settings window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    #[default]
    Display,
    Data,
    Recording,
    AgentAccess,
}

/// What a table row says of its switch.
#[derive(Debug)]
pub struct SwitchRow {
    /// Its name in `settings.set`, its answer and the saved desk.
    pub id: &'static str,
    pub section: SettingsSection,
    /// What a saved desk that does not name the switch restores, and what a new
    /// desk opens with; the history switches open with `HistorySettings`' own.
    pub default: bool,
    pub label: &'static str,
    pub description: &'static str,
}

/// Declares every on/off switch, in the order the pages and `settings.set` take
/// them. A comment on a row is its field's description in the published schema.
macro_rules! setting_switches {
    ($($(#[$doc:meta])* $switch:ident: $id:ident {
        section: $section:ident,
        default: $default:literal,
        label: $label:expr,
        description: $description:expr,
        behaviour: $behaviour:literal, $title:literal,
    })+) => {
        /// An on/off switch the Settings window and `settings.set` both turn.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum SettingSwitch {
            $($switch,)+
        }

        static SWITCH_ROWS: &[SwitchRow] = &[$(SwitchRow {
            id: stringify!($id),
            section: SettingsSection::$section,
            default: $default,
            label: $label,
            description: $description,
        },)+];

        impl SettingSwitch {
            /// Every switch, in table order.
            pub const ALL: [Self; [$(stringify!($id)),+].len()] = [$(Self::$switch),+];
        }

        /// Each switch's row of the UI behaviour matrix.
        pub const SWITCH_BEHAVIOURS: &[UiBehaviour] = &[$(UiBehaviour {
            id: $behaviour,
            title: $title,
            keys: &[(Source::MenuEntry, $label)],
            mapping: Mapping::Capabilities(&["settings.set"]),
        },)+];

        /// Change Settings rows; each field left out stays as it is, and `{}` reads.
        #[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct SettingsSetInput {
            /// Minutes east of UTC, one of the offsets the Timezone row lists.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub timezone_offset_minutes: Option<i32>,
            $(
                $(#[$doc])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $id: Option<bool>,
            )+
            /// Record deals by default, wherever a feed carries a deal counter.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub record_deals: Option<bool>,
        }

        impl SettingsSetInput {
            /// The switches the call names, in table order.
            pub fn switches(self) -> impl Iterator<Item = (SettingSwitch, bool)> {
                [$((SettingSwitch::$switch, self.$id)),+]
                    .into_iter()
                    .filter_map(|(switch, on)| Some((switch, on?)))
            }

            /// Name `switch` in the call.
            pub fn set_switch(&mut self, switch: SettingSwitch, on: bool) {
                match switch {
                    $(SettingSwitch::$switch => self.$id = Some(on),)+
                }
            }
        }

        /// What the Settings rows show after the call.
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
        pub struct SettingsResult {
            pub timezone_offset_minutes: i32,
            pub timezone_label: String,
            /// The bundled theme's key, or `custom`.
            pub theme: String,
            $(pub $id: bool,)+
            pub record_deals: bool,
        }

        impl From<SettingsReadings> for SettingsResult {
            fn from(readings: SettingsReadings) -> Self {
                Self {
                    timezone_offset_minutes: readings.timezone.minutes(),
                    timezone_label: readings.timezone.label(),
                    theme: readings.theme.map_or("custom", Builtin::key).to_owned(),
                    $($id: readings.switches.on(SettingSwitch::$switch),)+
                    record_deals: readings.record_deals,
                }
            }
        }
    };
}

setting_switches! {
    PerfReadings: perf_readings {
        section: Display,
        default: true,
        label: "Perf readings",
        description: "fps, frame time and trade count on the status bar",
        behaviour: "view.perf_readings.toggle",
            "Show fps, frame time and trade count on the status bar",
    }
    ProgressiveHistory: progressive_history {
        section: Data,
        default: true,
        label: "Progressive venue history",
        description: PROGRESSIVE_HISTORY_HOVER,
        behaviour: "history.progressive.toggle",
            "Build venue history backwards a week at a time, or in one request",
    }
    VenueLeadIn: venue_lead_in {
        section: Data,
        default: false,
        label: "Venue candles on charts cut by trades",
        description: VENUE_LEAD_IN_HOVER,
        behaviour: "history.venue_lead_in.toggle",
            "Put venue minute candles in front of bars cut by trades",
    }
}

impl SettingSwitch {
    /// Its row of the table.
    #[must_use]
    pub fn row(self) -> &'static SwitchRow {
        &SWITCH_ROWS[self as usize]
    }

    #[must_use]
    pub fn id(self) -> &'static str {
        self.row().id
    }
}

/// Whether each switch is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchValues([bool; SettingSwitch::ALL.len()]);

impl SwitchValues {
    /// The values `on` answers.
    #[must_use]
    pub fn of(on: impl FnMut(SettingSwitch) -> bool) -> Self {
        Self(SettingSwitch::ALL.map(on))
    }

    #[must_use]
    pub const fn on(&self, switch: SettingSwitch) -> bool {
        self.0[switch as usize]
    }

    pub fn set(&mut self, switch: SettingSwitch, on: bool) {
        self.0[switch as usize] = on;
    }
}

/// Every switch at its row's default.
impl Default for SwitchValues {
    fn default() -> Self {
        Self::of(|switch| switch.row().default)
    }
}

/// One row of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingRow {
    Appearance,
    Timezone,
    Switch(SettingSwitch),
    RecordDeals,
    AgentSwitch,
    ManageClients,
}

impl SettingsSection {
    /// Every section, in the order the window lists them.
    pub const ALL: [Self; 4] = [
        Self::Display,
        Self::Data,
        Self::Recording,
        Self::AgentAccess,
    ];

    /// What the window's list calls it.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Display => "Display",
            Self::Data => "Data",
            Self::Recording => "Recording",
            Self::AgentAccess => "Agent access",
        }
    }

    /// Its control in the scene, selected while the window shows it.
    #[must_use]
    pub const fn control_id(self) -> &'static str {
        match self {
            Self::Display => "settings.section.display",
            Self::Data => "settings.section.data",
            Self::Recording => "settings.section.recording",
            Self::AgentAccess => "settings.section.agent_access",
        }
    }

    /// The rows it holds, top to bottom: its own, then its switches.
    #[must_use]
    pub fn rows(self) -> Vec<SettingRow> {
        let own: &[SettingRow] = match self {
            Self::Display => &[SettingRow::Appearance, SettingRow::Timezone],
            Self::Data => &[],
            Self::Recording => &[SettingRow::RecordDeals],
            Self::AgentAccess => &[SettingRow::AgentSwitch, SettingRow::ManageClients],
        };
        let switches = SettingSwitch::ALL
            .into_iter()
            .filter(|switch| switch.row().section == self)
            .map(SettingRow::Switch);
        own.iter().copied().chain(switches).collect()
    }
}

impl SettingRow {
    /// The row's name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance…",
            Self::Timezone => "Timezone",
            Self::Switch(switch) => switch.row().label,
            Self::RecordDeals => "Record deals by default",
            Self::AgentSwitch => "Local agent access",
            Self::ManageClients => "Manage clients…",
        }
    }

    /// The line under the name.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Appearance => "Colours, fonts and the bubble look",
            Self::Timezone => "Axis and status-bar clock",
            Self::Switch(switch) => switch.row().description,
            Self::RecordDeals => {
                "Start writing the venue's deal counter when a MetaTrader B3 symbol connects"
            }
            Self::AgentSwitch => {
                "Lets a local tool such as Codex or Claude read this window, with the scopes \
                 chosen under Manage clients…. Granted data may be sent to the model provider."
            }
            Self::ManageClients => "Who is connected, what each may do, and how to revoke it",
        }
    }
}

/// What a Settings row asks the window to do, for the rows a connection may
/// settle too. The Agent access rows widen a connection's own authority, so
/// they are not acts here: only the window's own draw carries them out. Nor
/// is the theme, which `appearance.apply` sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingsAct {
    /// Bring the chart settings up on Candles, for the focused chart.
    OpenAppearance,
    Timezone(TzOffset),
    Switch(SettingSwitch, bool),
    RecordDeals(bool),
}

/// One desk-level act asked of the window (Settings window, startup desk,
/// export/import dialogs, reopen-on-launch choice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskAct {
    /// Bring Settings up on this section.
    OpenSettings(SettingsSection),
    /// Write the desk as what the app opens on; the reason is what the save
    /// event records.
    Save(&'static str),
    /// Forget the saved desk. With `saved_only`, a file that holds standing
    /// choices and no desk is left alone; the trader's own reset clears it.
    Forget { saved_only: bool },
    /// Raise the export dialog.
    PickExport,
    /// Raise the import dialog.
    PickImport,
    /// Say whether the next launch reopens the last tabs.
    SetReopen(bool),
}

/// What the two settings windows show, each while it is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsShown {
    pub section: Option<SettingsSection>,
    /// The chart settings window's tab.
    pub chart_tab: Option<ChartSettingsTab>,
}

impl SettingsShown {
    #[must_use]
    pub const fn new(
        section: Option<SettingsSection>,
        chart_tab: Option<ChartSettingsTab>,
    ) -> Self {
        Self { section, chart_tab }
    }
}

/// The values the rows show, read from their owners.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SettingsReadings {
    pub timezone: TzOffset,
    /// The bundled theme in use; `None` when a custom one is.
    pub theme: Option<Builtin>,
    pub switches: SwitchValues,
    pub record_deals: bool,
}

#[cfg(test)]
#[path = "settings_sections_tests.rs"]
mod settings_sections_tests;
