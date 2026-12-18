//! Paper's wiring: the window's lent calls are the paper owner (the
//! `trade.*` calls reach it through `WorkspaceLender`); the settings adapter
//! that tells every tab a ticket setting is the workspace runtime's.

pub(super) mod panel_effects;

use quantick_control_handlers::session_journal_export::ExportRefusal;
use quantick_control_handlers::trade::{ChartPick, PaperOwner, PickRefusal};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_ui_model::paper_report::LedgerAction;

pub(crate) use quantick_session::paper::SharedChange as PaperSettingsChange;
pub(super) use quantick_shell_runtime::paper_account::{
    apply_journal_edit_across, follow_journals, journal_scope,
};

/// The paper settings' owner over the window's tabs.
pub(crate) type PaperSettingsAdapter<'a> =
    quantick_shell_runtime::workspace_runtime::PaperSettingsAdapter<'a, crate::shell::EguiShell>;

/// The desk is the active tab's and not an addressed one: an order belongs to
/// the symbol the trader is looking at. Fallible, though the active index
/// should always hold a tab: a `trade.*` call answers "no chart open" rather
/// than panic the trading application, and a call and its read-back resolve
/// the same tab.
impl PaperOwner for super::workspace_calls::WorkspaceCalls<'_> {
    fn active_desk(&self) -> Option<&dyn quantick_control_handlers::trade::TradeDesk> {
        let tabs = &self.runtime.tabs;
        Some(&tabs.get(tabs.active_index())?.paper)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn quantick_control_handlers::trade::TradeDesk> {
        let tabs = &mut self.runtime.tabs;
        Some(&mut tabs.get_mut(tabs.active_index())?.paper)
    }
    fn persist(&mut self, change: PaperSettingsChange) {
        self.runtime.paper_settings().persist(change);
    }
    fn route_call(&mut self) -> Option<quantick_paper::route::RouteCall<'_>> {
        Some(self.runtime.route(self.config))
    }
    fn export_journal(&mut self) -> Result<(std::path::PathBuf, usize), ExportRefusal> {
        let tabs = &mut self.runtime.tabs;
        let tab = tabs
            .get_mut(tabs.active_index())
            .ok_or(ExportRefusal::NoChart)?;
        Ok(tab.paper.account.export_now()?)
    }
    fn journal_scope(&self) -> JournalScope {
        journal_scope(&self.runtime.tabs)
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        self.runtime.tz
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        apply_journal_edit_across(&mut self.runtime.tabs, edit)
    }
    fn pick_ledger_trade(&mut self, pick: Option<ChartPick<'_>>) -> Result<bool, PickRefusal> {
        let tab = self.runtime.active_tab_mut();
        let ledger = tab.paper.account_mut().pick_ledger_trade(pick)?;
        if let Some(LedgerAction::Centre(from, to)) = ledger {
            super::frame::panels::center_flow_on_trade(tab, from, to, false);
        }
        Ok(ledger.is_some())
    }
}
