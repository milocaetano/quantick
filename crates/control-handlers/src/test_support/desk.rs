use super::FakeWindow;
use crate::settings::SettingsOwner;
use quantick_control_wire::settings_sections::{SettingsAct, SettingsReadings, SettingsSection};
use quantick_workspace::workspace_commit::DeskWrite;

/// The fake window's desk.
struct FakeDesk;

impl crate::lend::Lend<crate::desk::Desk> for FakeWindow {
    fn lend(&mut self) -> Box<dyn crate::desk::DeskOwner + '_> {
        Box::new(FakeDesk)
    }
}

impl SettingsOwner for FakeDesk {
    fn readings(&self) -> SettingsReadings {
        SettingsReadings::default()
    }
    fn settle(&mut self, _act: SettingsAct) {}
}

impl crate::desk::DeskOwner for FakeDesk {
    fn commit(&mut self, _write: DeskWrite) -> bool {
        false
    }
    fn open_settings(&mut self, _section: SettingsSection) {}
    fn pick_export(&mut self) -> bool {
        false
    }
    fn pick_import(&mut self) -> bool {
        false
    }
    fn reopens_on_launch(&self) -> bool {
        false
    }
}
