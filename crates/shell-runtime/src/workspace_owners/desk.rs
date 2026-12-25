//! The desk over the workspace's tabs: the `desk.*` acts, the Settings rows
//! (`settings.*`) and each tab's deal recorder (`feed.deal_recording.set`)
//! land here. The one painted thing they reach, the Settings window a
//! `settings.open` brings up, is the window's [`DeskChrome`].

use quantick_control_handlers::deal_recorder::{DealRecorder, DealRecordingPort};
use quantick_control_handlers::desk::DeskOwner;
use quantick_control_handlers::settings::SettingsOwner;
use quantick_control_wire::settings_sections::{
    DeskAct, SettingSwitch, SettingsAct, SettingsReadings, SettingsSection,
};
use quantick_orderflow::ConfigDoor;
use quantick_session::tab_shell::TabShell;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_ui_model::settings_window::shown_switches;
use quantick_workspace::workspace_commit::DeskWrite;

use super::{ThemeChrome, WorkspaceOwners};
use crate::arrangement_adapter::ArrangementChrome;
use crate::deal_recording;
use crate::workspace_picker;

/// What the desk owner needs of the window's painted chrome.
pub trait DeskChrome {
    /// Bring the Settings window up on `section`, on the window that last
    /// held Settings or Help, else the main window.
    fn open_settings(&mut self, section: SettingsSection);
}

/// Every value a Settings row shows, and the row acts, on the workspace.
impl<S: TabShell + 'static, C: ThemeChrome> SettingsOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn readings(&self) -> SettingsReadings {
        let tab = self.runtime.tabs.get(self.runtime.tabs.active_index());
        let feed = tab.map_or(self.config.default_feed.as_str(), |tab| &tab.core.feed_id);
        SettingsReadings {
            timezone: self.runtime.tz,
            theme: self.runtime.appearance.builtin(),
            switches: shown_switches(&self.runtime.switches, &self.runtime.history),
            record_deals: (self.config).records_by_default(*self.record_deals, feed),
        }
    }

    fn settle(&mut self, act: SettingsAct) {
        match act {
            SettingsAct::OpenAppearance => {
                self.layer_wiring()
                    .settings_host()
                    .open_target_settings(ChartSettingsTab::Candles, None);
            }
            SettingsAct::Timezone(tz) => self.runtime.tz = tz,
            SettingsAct::Switch(SettingSwitch::ProgressiveHistory, on) => {
                self.runtime.history.progressive_history = on;
            }
            SettingsAct::Switch(SettingSwitch::VenueLeadIn, on) => {
                self.runtime.history.venue_lead_in = on;
            }
            SettingsAct::Switch(switch, on) => self.runtime.switches.set(switch, on),
            SettingsAct::RecordDeals(on) => {
                deal_recording::set_default(self.record_deals, &mut self.runtime.tabs, on);
            }
        }
    }
}

/// `feed.deal_recording.set` reaches each tab's own recorder.
impl<S: TabShell + 'static, C> DealRecordingPort for WorkspaceOwners<'_, S, C> {
    fn deal_recorder(&mut self, index: usize) -> Option<&mut dyn DealRecorder> {
        Some(self.runtime.tabs.get_mut(index)?)
    }
}

/// The desk lent to a call: this window's, always.
impl<'a, S: TabShell + 'static, C> From<WorkspaceOwners<'a, S, C>>
    for Option<Box<dyn DeskOwner + 'a>>
where
    S::Flow: ConfigDoor,
    C: DeskChrome + ThemeChrome + ArrangementChrome<S> + 'a,
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Some(Box::new(owners))
    }
}

/// `settings.open` and the `desk.*` calls land on the same acts as the `⋮` rows.
impl<S: TabShell + 'static, C> DeskOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
    C: DeskChrome + ThemeChrome + ArrangementChrome<S>,
{
    fn act(&mut self, act: DeskAct) -> bool {
        match act {
            DeskAct::OpenSettings(section) => {
                self.chrome.open_settings(section);
                true
            }
            DeskAct::Save(reason) => self.commit_desk(DeskWrite::Save(reason)),
            DeskAct::Forget { saved_only: true } => self.commit_desk(DeskWrite::ForgetSavedDesk),
            DeskAct::Forget { saved_only: false } => self.commit_desk(DeskWrite::Forget),
            DeskAct::PickExport => {
                let free = !self.runtime.workspace.picker_mut().is_open();
                self.runtime.open_export();
                free
            }
            DeskAct::PickImport => {
                let home = self.runtime.home.home;
                let picker = self.runtime.workspace.picker_mut();
                let free = !picker.is_open();
                workspace_picker::open_import(picker, home);
                free
            }
            DeskAct::SetReopen(reopen) => self.commit_desk(DeskWrite::SetReopen(reopen)),
        }
    }
    fn reopens_on_launch(&self) -> bool {
        self.runtime.workspace.files.session().save_on_exit()
    }
}
