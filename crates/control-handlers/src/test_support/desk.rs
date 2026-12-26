use super::{FakeTab, FakeWindow};
use crate::deal_recorder::{DealRecorder, DealRecordingPort};
use crate::settings::SettingsOwner;
use quantick_control_wire::settings_sections::{SettingsAct, SettingsReadings, SettingsSection};
use quantick_workspace::workspace_commit::DeskWrite;

/// The fake window's desk: its tabs' recorders and the record-by-default row.
struct FakeDesk<'a> {
    tabs: &'a mut Vec<FakeTab>,
    record_by_default: &'a mut Option<bool>,
}

impl crate::lend::Lend<crate::desk::Desk> for FakeWindow {
    fn lend(&mut self) -> Box<dyn crate::desk::DeskOwner + '_> {
        let (tabs, record_by_default) = (&mut self.tabs, &mut self.record_by_default);
        Box::new(FakeDesk {
            tabs,
            record_by_default,
        })
    }
}

impl DealRecordingPort for FakeDesk<'_> {
    fn deal_recorder(&mut self, index: usize) -> Option<&mut dyn DealRecorder> {
        Some(self.tabs.get_mut(index)?)
    }
}

impl SettingsOwner for FakeDesk<'_> {
    fn readings(&self) -> SettingsReadings {
        SettingsReadings {
            record_deals: self.record_by_default.unwrap_or_default(),
            ..SettingsReadings::default()
        }
    }
    fn settle(&mut self, act: SettingsAct) {
        if let SettingsAct::RecordDeals(on) = act {
            *self.record_by_default = Some(on);
        }
    }
}

impl crate::desk::DeskOwner for FakeDesk<'_> {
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
