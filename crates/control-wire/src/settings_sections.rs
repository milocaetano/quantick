//! The Settings window as data: its sections and the rows each one holds.
//!
//! The app paints this
//! table and carries out what a row asks; nothing here knows a pixel.

use quantick_engine::civil::TzOffset;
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

/// One row of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingRow {
    Appearance,
    Timezone,
    PerfReadings,
    ProgressiveHistory,
    VenueLeadIn,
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

    /// The rows it holds, top to bottom.
    #[must_use]
    pub const fn rows(self) -> &'static [SettingRow] {
        match self {
            Self::Display => &[
                SettingRow::Appearance,
                SettingRow::Timezone,
                SettingRow::PerfReadings,
            ],
            Self::Data => &[SettingRow::ProgressiveHistory, SettingRow::VenueLeadIn],
            Self::Recording => &[SettingRow::RecordDeals],
            Self::AgentAccess => &[SettingRow::AgentSwitch, SettingRow::ManageClients],
        }
    }
}

impl SettingRow {
    /// The row's name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance…",
            Self::Timezone => "Timezone",
            Self::PerfReadings => "Perf readings",
            Self::ProgressiveHistory => "Progressive venue history",
            Self::VenueLeadIn => "Venue candles on charts cut by trades",
            Self::RecordDeals => "Record deals by default",
            Self::AgentSwitch => "Local agent access",
            Self::ManageClients => "Manage clients…",
        }
    }

    /// The line under the name.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Appearance => "Colours, fonts and the bubble look",
            Self::Timezone => "Axis and status-bar clock",
            Self::PerfReadings => "fps, frame time and trade count on the status bar",
            Self::ProgressiveHistory => PROGRESSIVE_HISTORY_HOVER,
            Self::VenueLeadIn => VENUE_LEAD_IN_HOVER,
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
    PerfReadings(bool),
    ProgressiveHistory(bool),
    VenueLeadIn(bool),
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
    pub show_perf: bool,
    pub progressive_history: bool,
    pub venue_lead_in: bool,
    pub record_deals: bool,
}

#[cfg(test)]
#[path = "settings_sections_tests.rs"]
mod settings_sections_tests;
