//! Paper's wiring: the window's lent calls are the paper owner (the
//! `trade.*` calls reach it through `WorkspaceLender`), and the settings
//! adapter tells every tab a ticket setting, then writes `paper-state.toml`.

pub(super) mod panel_effects;

use std::path::PathBuf;

use quantick_control_handlers::session_journal_export::ExportRefusal;
use quantick_control_handlers::trade::{ChartPick, PaperOwner, PickRefusal};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError, apply_journal_edit, edit_toast,
};
use quantick_platform::dialog::{DialogAnswer, DialogKind, DialogRequest};

use super::arrangement_host::ArrangementHost;
use crate::paper_trading::PaperTrading;
use crate::workspace_store::WorkspaceStore;

pub(crate) use quantick_session::paper::SharedChange as PaperSettingsChange;

/// The paper settings' two ports: every tab's simulator, and the store that
/// knows where trades go and whether a folder dialog is open.
pub(crate) struct PaperSettingsAdapter<'a> {
    pub(super) tabs: &'a mut ArrangementHost,
    pub(super) workspace: &'a mut WorkspaceStore,
}

impl PaperSettingsAdapter<'_> {
    fn active(&self) -> &PaperTrading {
        &self.tabs[self.tabs.active_index()].paper
    }

    /// Ask the operating system for a trades folder, off the UI thread —
    /// the panel's "choose where trades are saved". One dialog at a time.
    pub(crate) fn open_trades_dir_picker(&mut self) {
        // Start where trades actually go right now — under an env override
        // that is the override's folder, not the stored base.
        let start = self.active().account().trades_dir().to_path_buf();
        self.workspace.trades_dir_picker().open(
            (),
            DialogRequest {
                thread: "quantick-trades-dir-picker",
                title: "Choose where trades are saved",
                kind: DialogKind::PickFolder,
                filter: None,
                start_dir: Some(start),
                file_name: None,
            },
        );
    }

    /// Land the picked folder: every tab journals there from now on, and
    /// the choice is remembered across restarts (`paper-state.toml`) —
    /// files already written stay where they are.
    pub(crate) fn poll_trades_dir_picker(&mut self) {
        if let Some(((), DialogAnswer::Chosen(dir))) = self.workspace.trades_dir_picker().poll() {
            self.set_trades_dir(dir);
        }
    }

    fn set_trades_dir(&mut self, dir: PathBuf) {
        quantick_session::paper::record_trades_dir(
            &crate::store_home::path(quantick_paper::state::STATE_FILE),
            &dir,
        );
        self.workspace.files.set_trades_dir(dir);
        for tab in self.tabs.iter_mut() {
            tab.paper
                .account_mut()
                .set_trades_dir(self.workspace.files.trades_dir().to_path_buf());
        }
    }

    /// Fan out and save the active tab's copy of one shared setting now, through
    /// the queue a click uses: a named call leaves the trace a click does.
    pub(crate) fn persist(&mut self, change: PaperSettingsChange) {
        let active = self.tabs.active_index();
        self.tabs.runtime_mut(active).paper.share_later(change);
        self.share_pending();
    }

    /// Fan out and save every shared setting any tab queued; none, no write.
    pub(crate) fn share_pending(&mut self) {
        let mut tabs: Vec<_> = self.tabs.iter_mut().map(|tab| &mut *tab.paper).collect();
        quantick_session::paper::share_pending(
            &mut tabs,
            &crate::store_home::path(quantick_paper::state::STATE_FILE),
        );
    }
}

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
        let tab = (tabs.get_mut(tabs.active_index())).ok_or(ExportRefusal::NoChart)?;
        tab.paper.account.export_now()
    }
    fn journal_scope(&self) -> JournalScope {
        journal_scope(&self.runtime.tabs)
    }
    fn journal_timezone(&self) -> crate::timezone::TzOffset {
        self.runtime.tz
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        apply_journal_edit_across(&mut self.runtime.tabs, edit)
    }
    fn pick_ledger_trade(&mut self, pick: Option<ChartPick<'_>>) -> Result<bool, PickRefusal> {
        let tab = self.runtime.active_tab_mut();
        let (report, env) = tab.paper.account_mut().report_parts();
        report.saved_rows(&env);
        let intent = report.pick(pick, env.live_closes(), env.symbol)?;
        let ledger = report.update(intent).ledger;
        if let Some(quantick_ui_model::paper_report::LedgerAction::Centre(from, to)) = ledger {
            super::frame::panels::center_flow_on_trade(tab, from, to, false);
        }
        Ok(ledger.is_some())
    }
}

/// The trades folder and every file any tab is still journaling to.
pub(super) fn journal_scope(tabs: &ArrangementHost) -> JournalScope {
    let active = &*tabs[tabs.active_index()].paper;
    quantick_session::paper::journal_scope(active, tabs.iter().map(|tab| &*tab.paper))
}

/// Share close notifications before the dock reads its tab's cached ledger.
pub(super) fn follow_journals(tabs: &mut ArrangementHost) {
    let writers: Vec<_> = tabs
        .iter_with_ids_mut()
        .filter_map(|(id, tab)| tab.paper.account_mut().take_journal_write().then_some(id))
        .collect();
    for (id, tab) in tabs.iter_with_ids_mut() {
        if quantick_session::paper::rereads_journal(&writers, &id) {
            tab.paper.account_mut().invalidate_history();
        }
    }
}

/// One session edit, from a ledger gesture or a capability alike: every
/// tab's live file is refused, a done edit has every ledger and report
/// re-read the folder — a refused one changed nothing to re-read — and the
/// toast lands on the active tab either way.
pub(super) fn apply_journal_edit_across(
    tabs: &mut ArrangementHost,
    edit: &JournalEdit,
) -> Result<JournalEditOutcome, SessionEditError> {
    let outcome = apply_journal_edit(&journal_scope(tabs), edit);
    if outcome.is_ok() {
        for tab in tabs.iter_mut() {
            let (report, env) = tab.paper.account_mut().report_parts();
            report.journal_edited(&env);
        }
    }
    let index = tabs.active_index();
    tabs.runtime_mut(index)
        .paper
        .show_toast(edit_toast(&outcome));
    outcome
}
