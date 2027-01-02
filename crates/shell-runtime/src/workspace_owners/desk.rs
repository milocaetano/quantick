//! The desk over the workspace's tabs: the `desk.*` acts and the Settings
//! rows (`settings.*`) land here. The one painted thing they reach, the
//! Settings window a `settings.open` brings up, is the window's
//! [`WindowChrome`].

use quantick_control_handlers::desk::DeskOwner;
use quantick_control_handlers::settings::SettingsOwner;
use quantick_control_wire::settings_sections::{
    SettingSwitch, SettingsAct, SettingsReadings, SettingsSection,
};
use quantick_orderflow::ConfigDoor;
use quantick_session::tab_shell::TabShell;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_ui_model::settings_window::shown_switches;
use quantick_workspace::workspace_commit::DeskWrite;

use super::{ThemeChrome, WindowChrome, WorkspaceOwners};
use crate::arrangement_adapter::ArrangementChrome;
use crate::workspace_picker;

/// Every value a Settings row shows, and the row acts, on the workspace.
impl<S: TabShell + 'static, C: ThemeChrome> SettingsOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn readings(&self) -> SettingsReadings {
        SettingsReadings {
            timezone: self.runtime.tz,
            theme: self.runtime.appearance.builtin(),
            switches: shown_switches(&self.runtime.switches, &self.runtime.history),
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
        }
    }
}

/// `settings.open` and the `desk.*` calls land on the same acts as the `⋮` rows.
impl<S: TabShell + 'static, C> DeskOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
    C: WindowChrome<S> + ThemeChrome + ArrangementChrome<S>,
{
    fn commit(&mut self, write: DeskWrite) -> bool {
        self.commit_desk(write)
    }
    fn open_settings(&mut self, section: SettingsSection) {
        self.chrome.open_settings(section);
    }
    fn pick_export(&mut self) -> bool {
        let free = !self.runtime.workspace.picker_mut().is_open();
        self.runtime.open_export();
        free
    }
    fn pick_import(&mut self) -> bool {
        let home = self.runtime.home.home;
        let picker = self.runtime.workspace.picker_mut();
        let free = !picker.is_open();
        workspace_picker::open_import(picker, home);
        free
    }
    fn reopens_on_launch(&self) -> bool {
        self.runtime.workspace.files.session().save_on_exit()
    }
}
