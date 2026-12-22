#![allow(clippy::unreachable)]

use std::path::PathBuf;

use crate::paper_account::PaperAccount as HostAccount;
use quantick_control_handlers::trade::{PaperHost, PaperOwner, TradeDesk};
use quantick_engine::civil::TzOffset;
use quantick_paper::{
    PaperAccount,
    report::session_edit::{JournalEdit, JournalEditOutcome, JournalScope, SessionEditError},
};
use quantick_session::paper::{SharedChange, TabPaper, TradeCommand};
use quantick_ui_model::command::UiCommand;

use super::execute;

/// A window with or without a trade desk on its active tab.
#[derive(Default)]
struct FakeHost {
    trade_desk: Option<FakeTradeDesk>,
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
