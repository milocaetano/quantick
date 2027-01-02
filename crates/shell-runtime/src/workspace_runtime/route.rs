//! The workspace's paper owners: the tabs as the route session reaches them,
//! and the settings adapter that tells every tab a ticket setting, then
//! writes `paper-state.toml`.
//!
//! Every routing decision is `quantick_paper::route`'s [`BrokerSession`]; the
//! venue is built by `quantick_feed`'s connector, of the runtime's chosen one.
//! For an execution plugin it also judges the active chart against the config
//! and holds the app's exit until the plugin's session has ended.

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
use quantick_sources::config::{PluginVenueSettings, VenueGrant};
use quantick_stores::config::AppConfig;
use quantick_ui_model::lamps::{self, RowLamp};
use quantick_workspace::arrangement::Arrangement;

use super::RouteStage;
use crate::workspace_store::WorkspaceStore;

/// The most the app's exit waits for an execution plugin: longer than any end
/// its session allows.
const EXIT_PATIENCE_MS: i64 = 30_000;
/// How long a warning said at a close stays said: the next close leaves.
const WARNED_MS: i64 = 60_000;
const EXIT_NOT_CARRIED: &str = "an exit was not carried out - check the position and the orders at the broker's own terminal; the execution plugin is disconnected, close the window again to leave";

/// What the app's exit does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStep {
    /// Keep the window hidden and ask again.
    Wait,
    /// Bring the window back and stay: the trader has something to read.
    Show,
    /// Close.
    Leave,
}

/// What this host remembers about an execution plugin between frames.
#[derive(Debug, Default)]
pub struct PluginRoute {
    /// Why the config last refused the active chart, logged once per change.
    block: Option<String>,
    /// When the exit began to wait.
    exit_since_ms: Option<i64>,
    /// The trader was shown an exit that was not carried out.
    told: bool,
    /// What was said at a close, and when.
    warned: Vec<(String, i64)>,
    /// The close asked for before the window was brought back is still to come.
    queued_close: bool,
}

/// The execution plugin chosen, with its grant.
fn plugin_grant<'a>(
    config: &'a AppConfig,
    chosen: Option<&VenueGrant>,
) -> Option<(String, &'a PluginVenueSettings)> {
    let Some(VenueGrant::Plugin(id)) = chosen else {
        return None;
    };
    let grant = config.broker.plugins.get(id)?;
    Some((id.clone(), grant))
}

impl PluginRoute {
    /// Whether the config lets `tab`'s chart trade through the chosen
    /// plugin, or `None` when the chosen venue is no plugin.
    pub(super) fn judge<S: TabShell>(
        &mut self,
        config: &AppConfig,
        chosen: Option<&VenueGrant>,
        tab: &Tab<S>,
    ) -> Option<bool> {
        plugin_grant(config, chosen)?;
        let block = config.execution_block(chosen, &tab.core.feed_id, &tab.core.symbol);
        if block != self.block {
            if let Some(why) = &block {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PLUGIN_ROUTE_BLOCKED",
                    %why,
                    action = "chart_stays_on_the_simulator",
                    "the config refuses this chart on the execution plugin"
                );
            }
            self.block.clone_from(&block);
        }
        Some(block.is_none())
    }

    /// Whether the close arriving now is one asked for before the window was
    /// brought back, which must not close it. True once.
    pub fn keeps_open(&mut self) -> bool {
        std::mem::take(&mut self.queued_close)
    }

    /// Whether the exit stops, before anything ends, to say `words`: once in
    /// [`WARNED_MS`] for each, and not after an exit that was not carried out.
    /// `own` is a close this app sent, with no other queued behind it.
    pub(super) fn stops_for(&mut self, words: &str, now_ms: i64, own: bool) -> bool {
        (self.warned).retain(|(_, at)| (0..WARNED_MS).contains(&now_ms.saturating_sub(*at)));
        let said = |(told, _): &(String, i64)| told == words || told == EXIT_NOT_CARRIED;
        let stops = self.exit_since_ms.is_none() && !self.warned.iter().any(said);
        if stops {
            self.warned.push((words.to_owned(), now_ms));
            self.queued_close = !own;
        }
        stops
    }

    /// What the exit does at `now_ms`, with the connector `ended` or not and,
    /// once ended, an exit `unsent` or not.
    pub(super) fn step(&mut self, now_ms: i64, ended: bool, unsent: bool, own: bool) -> ExitStep {
        let since_ms = *self.exit_since_ms.get_or_insert(now_ms);
        if !ended {
            if now_ms.saturating_sub(since_ms) < EXIT_PATIENCE_MS {
                return ExitStep::Wait;
            }
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PLUGIN_EXIT_GAVE_UP",
                action = "close_and_check_the_broker",
                "the execution plugin did not end in time"
            );
            return ExitStep::Leave;
        }
        self.exit_since_ms = None;
        if unsent && !self.told {
            (self.told, self.queued_close) = (true, !own);
            self.warned.push((EXIT_NOT_CARRIED.to_owned(), now_ms));
            return ExitStep::Show;
        }
        ExitStep::Leave
    }
}

/// The granted venue that is not `chosen`.
fn other_venue(config: &AppConfig, chosen: Option<&VenueGrant>) -> Option<VenueGrant> {
    let mut granted = config.broker.granted_venues().into_iter();
    granted.find(|venue| Some(venue) != chosen)
}

/// The session the window holds: the chosen execution plugin's connector, or
/// the configured MetaTrader one, its kill-switch file beside the trading
/// lock's (`path`) unless configured. The plugin's last request number is kept
/// there too.
#[must_use]
pub fn broker_session(
    config: &AppConfig,
    chosen: Option<&VenueGrant>,
    path: fn(&str) -> PathBuf,
) -> BrokerSession {
    let name = |venue: VenueGrant| match venue {
        VenueGrant::MetaTrader => "MetaTrader 5".to_owned(),
        VenueGrant::Plugin(id) => id,
    };
    let here = chosen.cloned().map(name).unwrap_or_default();
    let other = other_venue(config, chosen).map(name);
    if let Some((id, grant)) = plugin_grant(config, chosen) {
        let numbers = path(&format!("plugin-{id}-requests.json"));
        let connector =
            quantick_feed::plugin_venue::PluginVenueConnector::new(id, grant.clone(), numbers);
        let session = BrokerSession::new(Box::new(connector), grant.allow_agent_orders);
        // One for every plugin: it names accounts, not plugins.
        let session = session.kept_halt(path("plugin-kill-switch.halt"));
        return session.beside(here, other);
    }
    let mut mt5 = config.broker.metatrader.clone();
    (mt5.halt_file).get_or_insert_with(|| path(quantick_paper::trading_lock::store::HALT_FILE));
    let allow_agent_orders = mt5.allow_agent_orders;
    let halt_file = mt5.halt_file.clone();
    let connector = quantick_feed::mt5_bridge::exec::Mt5Connector::new(mt5);
    let session = BrokerSession::new(Box::new(connector), allow_agent_orders);
    session
        .halt_file(halt_file)
        .beside(here, other)
        .account_wide()
}

impl<S: TabShell> super::WorkspaceRuntime<S> {
    /// Build the route session again from `config`, its stores where this
    /// run keeps them.
    pub fn reopen_broker(&mut self, config: &AppConfig) {
        self.plugin_route = PluginRoute::default();
        self.chosen = config.broker.launch_venue();
        self.broker = broker_session(config, self.chosen.as_ref(), self.home.path);
    }

    /// Change to the other granted venue once the session left has ended
    /// everything it started, so that two execution processes never run.
    pub fn follow_switch(&mut self, config: &AppConfig) {
        if !self.broker.switched() {
            return;
        }
        let Some(next) = other_venue(config, self.chosen.as_ref()) else {
            return;
        };
        self.plugin_route = PluginRoute::default();
        self.chosen = Some(next);
        let session = broker_session(config, self.chosen.as_ref(), self.home.path);
        let left = std::mem::replace(&mut self.broker, session);
        self.broker.carry(left);
    }

    /// One turn of the app's exit, asked every frame while the window is
    /// closing. Without an execution plugin it leaves at once. `own` is a close
    /// this app sent: none is queued behind it.
    pub fn exit_step(&mut self, config: &AppConfig, own: bool) -> ExitStep {
        if plugin_grant(config, self.chosen.as_ref()).is_none() {
            return ExitStep::Leave;
        }
        let words = self.route(config).close_warning();
        let now_ms = crate::metrics::wall_clock_ms();
        if let Some(why) = words.filter(|why| self.plugin_route.stops_for(why, now_ms, own)) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PLUGIN_EXIT_HELD",
                %why,
                action = "stay_open_until_closed_again",
                "the close was held to say what stays at the broker"
            );
            self.tell_active(&why);
            return ExitStep::Show;
        }
        let ended = self.route(config).wind_down();
        let unsent = ended && self.route(config).exit_unsent();
        let step = self.plugin_route.step(now_ms, ended, unsent, own);
        if step == ExitStep::Show {
            self.tell_active(EXIT_NOT_CARRIED);
        }
        step
    }

    fn tell_active(&mut self, sentence: &str) {
        let active = self.tabs.active_index();
        let desk = &mut self.tabs.runtime_mut(active).paper;
        desk.show_toast(sentence.to_owned());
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

    /// The top bar's lamps on the chart `account` trades from.
    #[must_use]
    pub fn lamps(&self, account: &PaperAccount) -> Vec<RowLamp> {
        let asset = account.lock_at().asset;
        let scripts = self.plugin_panel.lamps(account.symbol(), asset);
        lamps::lit(account, self.kill_notice().as_ref(), scripts)
    }
}

/// The workspace's tabs and config, as the route reaches them.
pub struct RouteTabs<'a, S: TabShell> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub config: &'a AppConfig,
    pub stage: RouteStage,
    /// The config's word on the active chart while a plugin is chosen.
    pub plugin_allows: Option<bool>,
    /// Whether a venue is chosen.
    pub broker_enabled: bool,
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
            broker_enabled: self.broker_enabled,
            source_routes: (self.plugin_allows)
                .unwrap_or_else(|| tab.capabilities(self.config).order_routing),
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
