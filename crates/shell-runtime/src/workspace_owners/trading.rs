//! The paper desk and the replay transport over the workspace's tabs: the
//! `trade.*`, journal and `replay.transport.set` calls land here. The one
//! painted thing they reach, the flow pane a ledger pick centres, is the
//! window's [`TradingChrome`].

use std::path::PathBuf;

use quantick_control::error::ControlError;
use quantick_control_handlers::built_in::PLUGINS;
use quantick_control_handlers::lock_list::LockList;
use quantick_control_handlers::lock_script::{LockDesk, files};
use quantick_control_handlers::plugin_list::Shelf;
use quantick_control_handlers::plugin_storage::PluginFiles;
use quantick_control_handlers::replay::wire::{DayFetchInput, DayFetchResult, RecordOp};
use quantick_control_handlers::replay::{ReplayTransport, ReplayTransportPort};
use quantick_control_handlers::script_strategy::LastListing;
use quantick_control_handlers::session_journal_export::ExportRefusal;
use quantick_control_handlers::tab_doors::TabHooks;
use quantick_control_handlers::trade::{ChartPick, PaperOwner, PickRefusal, TradeDesk};
use quantick_engine::civil::TzOffset;
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_paper::route::RouteCall;
use quantick_replay::recording::{RecordAsk, RecordStatus, RecordTarget};
use quantick_session::pane_live_trade::PrintPaper;
use quantick_session::paper::SharedChange;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::lock_list;
use quantick_ui_model::paper_report::LedgerAction;

use super::WorkspaceOwners;
use crate::paper_account::{PaperAccount, apply_journal_edit_across, journal_scope};
use crate::replay_desk;

/// What the trading owners need of the window's painted chrome.
pub trait TradingChrome<S: TabShell> {
    /// Centre `tab`'s flow pane on the round trip from `opened` to `closed`,
    /// quietly: the ledger pick's jump, on the chart area the pane last painted.
    fn centre_flow_on_trade(&mut self, tab: &mut Tab<S>, opened: i64, closed: i64);
}

/// The desk is the active tab's and not an addressed one: an order belongs to
/// the symbol the trader is looking at. Fallible, though the active index
/// should always hold a tab: a `trade.*` call answers "no chart open" rather
/// than panic the trading application, and a call and its read-back resolve
/// the same tab.
impl<S: TabShell + 'static, C: TradingChrome<S>> PaperOwner for WorkspaceOwners<'_, S, C>
where
    S::Desk: TradeDesk + PrintPaper<Account = PaperAccount> + 'static,
{
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        let tabs = &self.runtime.tabs;
        Some(&tabs.get(tabs.active_index())?.paper)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        let tabs = &mut self.runtime.tabs;
        Some(&mut tabs.get_mut(tabs.active_index())?.paper)
    }
    fn persist(&mut self, change: SharedChange) {
        self.runtime.paper_settings().persist(change);
    }
    fn route_call(&mut self) -> Option<RouteCall<'_>> {
        Some(self.runtime.route(self.config))
    }
    fn export_journal(&mut self) -> Result<(PathBuf, usize), ExportRefusal> {
        let tabs = &mut self.runtime.tabs;
        let tab = tabs
            .get_mut(tabs.active_index())
            .ok_or(ExportRefusal::NoChart)?;
        Ok((*tab.paper).account_mut().export_now()?)
    }
    fn journal_scope(&self) -> JournalScope {
        journal_scope(&self.runtime.tabs)
    }
    fn journal_timezone(&self) -> TzOffset {
        self.runtime.tz
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        apply_journal_edit_across(&mut self.runtime.tabs, edit)
    }
    fn pick_ledger_trade(&mut self, pick: Option<ChartPick<'_>>) -> Result<bool, PickRefusal> {
        let tab = self.runtime.active_tab_mut();
        let ledger = (*tab.paper).account_mut().pick_ledger_trade(pick)?;
        if let Some(LedgerAction::Centre(from, to)) = ledger {
            self.chrome.centre_flow_on_trade(tab, from, to);
        }
        Ok(ledger.is_some())
    }
}

/// The plugin folders as last read.
impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>> for &'a mut Shelf {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        &mut owners.runtime.plugin_panel.shelf
    }
}

/// The script library as last listed.
impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>> for LastListing<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        let found = owners.runtime.plugin_panel.shelf.found.as_ref();
        LastListing(found.map(|found| &found.listing))
    }
}

/// The watched lock scripts, with the launch's strategy library.
impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>> for LockDesk<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        lock_desk(owners, S::strategy_library())
    }
}

/// The locks over the active tab's chart, in one list.
impl<S: TabHooks + 'static, C> From<WorkspaceOwners<'_, S, C>> for LockList {
    fn from(owners: WorkspaceOwners<'_, S, C>) -> Self {
        locks_listed(owners, S::strategy_library())
    }
}

/// The lock scripts over the chart in view, read from `library`. Not bound to
/// the launch's hooks, so a test lends exactly what the window does.
pub(crate) fn lock_desk<'a, S: TabShell + 'static, C>(
    owners: WorkspaceOwners<'a, S, C>,
    library: Option<&'a str>,
) -> LockDesk<'a> {
    let tabs = &owners.runtime.tabs;
    let tab = tabs.get(tabs.active_index());
    LockDesk {
        chart: tab.and_then(|tab| tab.paper.counted_at()),
        locks: &mut owners.runtime.watched_locks,
        library,
        read: owners.runtime.plugin_panel.files(),
    }
}

/// Every lock over the chart in view; empty, with no account, with no chart.
pub(crate) fn locks_listed<S: TabShell + 'static, C>(
    owners: WorkspaceOwners<'_, S, C>,
    library: Option<&str>,
) -> LockList {
    let tabs = &owners.runtime.tabs;
    let Some(tab) = tabs.get(tabs.active_index()) else {
        return LockList::default();
    };
    let locks = &owners.runtime.watched_locks;
    match owners.runtime.plugin_panel.files() {
        Some(read) => lock_list::read(&tab.paper, locks, read),
        None => lock_list::read(&tab.paper, locks, files(library)),
    }
}

/// The files quantick keeps for its built-in plugins, beside the other stores.
impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>> for PluginFiles<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        PluginFiles {
            plugins: PLUGINS,
            path: Box::new(owners.runtime.home.path),
        }
    }
}

/// `replay.transport.set` reaches each tab's transport and the browser's folder.
impl<S: TabShell + 'static, C> ReplayTransportPort for WorkspaceOwners<'_, S, C>
where
    S::Port: ReplayTransport,
    S::Desk: TradeDesk + PrintPaper<Account = PaperAccount> + 'static,
{
    fn replay_transport(&mut self, index: usize) -> Option<&mut dyn ReplayTransport> {
        Some(&mut self.runtime.tabs.get_mut(index)?.port)
    }
    fn replay_folder(&self) -> PathBuf {
        self.replay.folder.trim().into()
    }
    fn replay_record(&mut self, index: usize, op: RecordOp) -> Option<RecordStatus> {
        let folder = self.replay_folder();
        let tab = self.runtime.tabs.get_mut(index)?;
        let ask = match op {
            RecordOp::Start => RecordAsk::Start(RecordTarget {
                folder,
                provider: self.config.provider_of(&tab.core.feed_id)?.to_owned(),
                symbol: tab.core.symbol.clone(),
            }),
            RecordOp::Stop => RecordAsk::Stop,
            RecordOp::Status => RecordAsk::Status,
        };
        tab.port.record(ask)
    }
    fn replay_fetch(&mut self, ask: &DayFetchInput) -> Result<DayFetchResult, ControlError> {
        let tabs = &self.runtime.tabs;
        let held = tabs.get(tabs.active_index()).and_then(replay_desk::held);
        let served = quantick_feed::plugin::replay_provider(&ask.provider).0;
        replay_desk::fetch(self.replay, self.replay_io, held, served, ask)
    }
}
