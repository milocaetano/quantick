#![allow(clippy::unreachable)]

use std::path::PathBuf;

use crate::paper_account::PaperAccount as HostAccount;
use quantick_control_handlers::{
    deal_recorder::{DealRecorder, DealRecordingPort},
    desk::{Desk, DeskOwner},
    lend::Lend,
    notify::{Attention, Notify},
    settings::{SettingsOwner, SettleError},
    trade::{PaperHost, PaperOwner, TradeDesk},
};
use quantick_control_wire::notify::AgentPopup;
use quantick_control_wire::settings_sections::{DeskAct, SettingsAct, SettingsReadings};
use quantick_engine::civil::TzOffset;
use quantick_paper::{
    PaperAccount,
    report::session_edit::{JournalEdit, JournalEditOutcome, JournalScope, SessionEditError},
};
use quantick_session::paper::{SharedChange, TabPaper, TradeCommand};
use quantick_ui_model::command::UiCommand;

use super::execute;

struct FakeHost {
    toasts: Vec<String>,
    desk_present: bool,
    desk_acts: Vec<DeskAct>,
    desk_result: bool,
    settings_settled: Vec<SettingsAct>,
    settings_refusal: Option<SettleError>,
    trade_desk: Option<FakeTradeDesk>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self {
            toasts: Vec::new(),
            desk_present: true,
            desk_acts: Vec::new(),
            desk_result: true,
            settings_settled: Vec::new(),
            settings_refusal: None,
            trade_desk: None,
        }
    }
}

/// A desk on the host's own account, whose report answers through it.
struct FakeTradeDesk(TabPaper<HostAccount>);

impl FakeTradeDesk {
    fn new() -> Self {
        let core = PaperAccount::with_trades_dir(PathBuf::new());
        Self(TabPaper::new(HostAccount::new(core)))
    }
}

impl std::ops::Deref for FakeTradeDesk {
    type Target = TabPaper<HostAccount>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for FakeTradeDesk {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

struct FakeDesk<'a>(&'a mut FakeHost);

impl SettingsOwner for FakeDesk<'_> {
    fn readings(&self) -> SettingsReadings {
        SettingsReadings::default()
    }
    fn settle(&mut self, act: SettingsAct) -> Result<(), SettleError> {
        if let Some(error) = self.0.settings_refusal.clone() {
            return Err(error);
        }
        self.0.settings_settled.push(act);
        Ok(())
    }
}

impl DealRecordingPort for FakeDesk<'_> {
    fn deal_recorder(&mut self, _: usize) -> Option<&mut dyn DealRecorder> {
        None
    }
}

impl DeskOwner for FakeDesk<'_> {
    fn act(&mut self, act: DeskAct) -> bool {
        self.0.desk_acts.push(act);
        self.0.desk_result
    }
}

impl Lend<Desk> for FakeHost {
    fn lend(&mut self) -> Option<Box<dyn DeskOwner + '_>> {
        self.desk_present
            .then(|| Box::new(FakeDesk(self)) as Box<dyn DeskOwner + '_>)
    }
}

struct FakePaper<'a>(&'a mut FakeHost);

impl PaperOwner for FakePaper<'_> {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        self.0
            .trade_desk
            .as_ref()
            .map(|desk| desk as &dyn TradeDesk)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        self.0
            .trade_desk
            .as_mut()
            .map(|desk| desk as &mut dyn TradeDesk)
    }
    fn persist(&mut self, _: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        JournalScope {
            dir: PathBuf::new(),
            live: Vec::new(),
        }
    }
    fn journal_timezone(&self) -> TzOffset {
        TzOffset::default()
    }
    fn edit_journal(&mut self, _: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        panic!("unused in ui_commands_tests")
    }
}

impl PaperHost for FakeHost {
    fn paper(&mut self) -> Box<dyn PaperOwner + '_> {
        Box::new(FakePaper(self))
    }
}

struct FakeAttention<'a>(&'a mut Vec<String>);

impl Attention for FakeAttention<'_> {
    fn show_popup(&mut self, _: AgentPopup) {}
    fn show_toast(&mut self, message: String) {
        self.0.push(message);
    }
    fn sound_alert(&mut self) -> Option<String> {
        None
    }
}

impl Lend<Notify> for FakeHost {
    fn lend(&mut self) -> Box<dyn Attention + '_> {
        Box::new(FakeAttention(&mut self.toasts))
    }
}

#[test]
fn trade_command_forwards_to_active_desk_and_noops_without_desk() {
    let mut host = FakeHost::default();
    assert!(!execute(&mut host, UiCommand::Trade(TradeCommand::Flatten)).expect("no desk ok"));

    host.trade_desk = Some(FakeTradeDesk::new());
    assert!(
        !execute(&mut host, UiCommand::Trade(TradeCommand::CancelAll))
            .expect("empty cancel executes")
    );
}
