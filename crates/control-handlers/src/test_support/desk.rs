use super::{FakeTab, FakeWindow};
use crate::deal_recorder::{DealRecorder, DealRecordingPort};
use crate::settings::SettingsOwner;
use quantick_control_wire::settings_sections::{SettingsAct, SettingsReadings};

/// The fake window's desk: its tabs' recorders and the record-by-default row.
struct FakeDesk<'a> {
    tabs: &'a mut Vec<FakeTab>,
    record_by_default: &'a mut Option<bool>,
}

impl crate::lend::Lend<crate::desk::Desk> for FakeWindow {
    fn lend(&mut self) -> Option<Box<dyn crate::desk::DeskOwner + '_>> {
        let (tabs, record_by_default) = (&mut self.tabs, &mut self.record_by_default);
        Some(Box::new(FakeDesk {
            tabs,
            record_by_default,
        }))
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
    fn act(&mut self, _act: quantick_control_wire::settings_sections::DeskAct) -> bool {
        false
    }
    fn reopens_on_launch(&self) -> bool {
        false
    }
}
