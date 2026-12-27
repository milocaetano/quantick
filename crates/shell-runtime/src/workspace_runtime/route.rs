//! The workspace's paper owners: the tabs as the route session reaches them,
//! and the settings adapter that tells every tab a ticket setting, then
//! writes `paper-state.toml`.
//!
//! Every routing decision is `quantick_paper::route`'s [`BrokerSession`]; the
//! venue is built by `quantick_feed`'s connector.

use std::borrow::{Borrow as _, BorrowMut as _};
use std::path::PathBuf;

use quantick_paper::PaperAccount;
use quantick_paper::route::{
    AccountsPort, BrokerSession, KillNotice, RouteHost, SourceFacts, Staged,
};
use quantick_platform::dialog::{DialogAnswer, DialogKind, DialogRequest};
use quantick_session::pane_live_trade::PrintPaper;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_workspace::arrangement::Arrangement;

use super::RouteStage;
use crate::workspace_store::WorkspaceStore;

/// The session the window holds: the configured MetaTrader connector, its
/// kill-switch file beside the trading lock's (`path`) unless configured.
#[must_use]
pub fn broker_session(config: &AppConfig, path: fn(&str) -> PathBuf) -> BrokerSession {
    let mut mt5 = config.broker.metatrader.clone();
    (mt5.halt_file).get_or_insert_with(|| path(quantick_paper::trading_lock::store::HALT_FILE));
    let allow_agent_orders = mt5.allow_agent_orders;
    // A halt file the bridge left: the simulators start latched too.
    let tripped = (mt5.halt_file.as_deref()).is_some_and(std::path::Path::exists);
    let connector = quantick_feed::mt5_bridge::exec::Mt5Connector::new(mt5);
    BrokerSession::new(Box::new(connector), allow_agent_orders).tripped(tripped)
}

impl<S: TabShell> super::WorkspaceRuntime<S> {
    /// Build the route session again from `config`, its stores where this
    /// run keeps them.
    pub fn reopen_broker(&mut self, config: &AppConfig) {
        self.broker = broker_session(config, self.home.path);
    }

    /// What the window showing the active chart says while the kill switch is on.
    #[must_use]
    pub fn kill_notice(&self) -> Option<KillNotice> {
        let tabs = self.tabs.iter_with_ids();
        let charts: Vec<&PaperAccount> =
            tabs.map(|(_, tab)| tab.paper.account().borrow()).collect();
        let view = self.active_tab().paper.account().borrow();
        self.broker.kill_notice(view, &charts)
    }
}

/// The workspace's tabs and config, as the route reaches them.
pub struct RouteTabs<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub config: &'a AppConfig,
    pub stage: RouteStage,
}

impl<S: TabShell> AccountsPort for RouteTabs<'_, S> {
    fn active_tab(&self) -> u64 {
        self.tabs.active_id()
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        self.tabs.by_id(key).map(|tab| tab.paper.account().borrow())
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        (self.tabs.by_id_mut(key)).map(|tab| tab.paper.account_mut().borrow_mut())
    }
    fn tabs(&self) -> Vec<u64> {
        self.tabs.iter_with_ids().map(|(id, _)| id).collect()
    }
}

impl<S: TabShell> RouteHost for RouteTabs<'_, S> {
    fn source(&self) -> SourceFacts {
        let tab = &self.tabs[self.tabs.active_index()];
        SourceFacts {
            broker_enabled: self.config.broker.metatrader.enabled,
            source_routes: tab.capabilities(self.config).order_routing,
            replay: tab.link.replay.is_some(),
        }
    }
    fn now_ms(&self) -> i64 {
        crate::metrics::wall_clock_ms()
    }
    fn ticket_quantity(&self) -> Option<rust_decimal::Decimal> {
        let tab = &self.tabs[self.tabs.active_index()];
        tab.paper.desk.ticket.quantity_preview()
    }
    fn toast(&mut self, text: String) {
        let active = self.tabs.active_index();
        self.tabs.runtime_mut(active).paper.show_toast(text);
    }
    fn staged(&self) -> Option<Staged> {
        let mark = self.tabs[self.tabs.active_index()].paper.mark_price();
        (self.stage)(mark, self.config)
    }
}

/// The paper settings' two ports: every tab's simulator, and the store that
/// knows where trades go and whether a folder dialog is open.
pub struct PaperSettingsAdapter<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub workspace: &'a mut WorkspaceStore,
}

/// The trades folder is the hosted account's: moving it tells the account's
/// report and ledger to re-read from the new home.
impl<S> PaperSettingsAdapter<'_, S>
where
    S: TabShell<Desk: PrintPaper<Account = crate::paper_account::PaperAccount>>,
{
    /// Ask the operating system for a trades folder, off the UI thread —
    /// the panel's "choose where trades are saved". One dialog at a time.
    pub fn open_trades_dir_picker(&mut self) {
        // Start where trades actually go right now — under an env override
        // that is the override's folder, not the stored base.
        let active = &self.tabs[self.tabs.active_index()].paper;
        let start = active.account().trades_dir().to_path_buf();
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
    pub fn poll_trades_dir_picker(&mut self) {
        if let Some(((), DialogAnswer::Chosen(dir))) = self.workspace.trades_dir_picker().poll() {
            self.set_trades_dir(dir);
        }
    }

    fn set_trades_dir(&mut self, dir: PathBuf) {
        quantick_session::paper::record_trades_dir(self.workspace.paper_state(), &dir);
        self.workspace.files.set_trades_dir(dir);
        for tab in self.tabs.iter_mut() {
            let dir = self.workspace.files.trades_dir().to_path_buf();
            tab.paper.account_mut().set_trades_dir(dir);
        }
    }
}

impl<S: TabShell> PaperSettingsAdapter<'_, S> {
    /// Fan out and save the active tab's copy of one shared setting now, through
    /// the queue a click uses: a named call leaves the trace a click does.
    pub fn persist(&mut self, change: quantick_session::paper::SharedChange) {
        let active = self.tabs.active_index();
        self.tabs.runtime_mut(active).paper.share_later(change);
        self.share_pending();
    }

    /// Fan out and save every shared setting any tab queued; none, no write.
    pub fn share_pending(&mut self) {
        let mut tabs: Vec<_> = self.tabs.iter_mut().map(|tab| &mut *tab.paper).collect();
        quantick_session::paper::share_pending(&mut tabs, self.workspace.paper_state());
    }
}
