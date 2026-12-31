//! The paper account's host: what the headless account cannot hold.
//!
//! The account itself — orders, fills, settlement, risk sizing, the journal
//! and the report numbers — is `quantick_paper::PaperAccount`, in a crate
//! below this one so the backtest and a bot drive the same money path the
//! chart does. What stays here is what that crate may not do: it reads no
//! environment, opens no dialog, runs no thread, reads no clock and holds no
//! window state. So this host owns
//!
//! - the performance report and the trades ledger's window state, re-read
//!   the moment the account says a close reached the journal;
//! - the import folder picker and the export writer, which need a thread,
//!   and the export's file stamp, which needs the wall clock.
//!
//! The cmd-trading settings and the armed chart click are the desk's
//! (`quantick_paper::desk`), beside the ticket they belong to.
//!
//! It dereferences to the account for reading only: each edit the ticket
//! makes is a named method here. It lends the account to the tab's paper
//! (`quantick_session::paper::TabPaper`), which holds it. A print (`PaperTrading::on_trade`) and a chart command re-read
//! the report at once; a close any other core call journals waits for
//! `settle`, run before the report window paints. The journal is read beside
//! the frame: what is shown stays, marked as updating, until the read lands.

use std::ops::Deref;
use std::path::PathBuf;

use quantick_control_handlers::trade::{DeskReport, ReportingAccount};
use quantick_engine::civil::TzOffset;
use quantick_paper::PaperAccount as Core;
use quantick_paper::order_strategies::OrderStrategy;
use quantick_paper::report::chart_trades::{FoundTrades, MarketRead};
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};
use quantick_paper::report::scope::PreparedReport;
use quantick_paper::report::snapshot::{ReportChange, ReportEnv, ReportReadout};

use crate::latest_read::{LatestRead, Read};
use crate::paper_report::ReportState;

mod export;

pub use export::ExportFailure;

/// The paper account, hosted: the headless account and the window-side state
/// that travels with it.
pub struct PaperAccount {
    /// The money path. Read through `Deref`; changed through this host's
    /// named methods or the tab's paper.
    core: Core,
    /// A close this host has consumed that the other tabs still need to see.
    journal_written: bool,
    /// The performance report and the trades ledger - the reading half of
    /// paper trading, which owns its own state (`ReportState`). Its numbers
    /// are cut in `quantick_paper::report`; this is the window around them.
    pub report: ReportState,
    /// The journaled trades the chart marks beside this session's, re-read
    /// as the report's journal generation moves.
    pub journaled: quantick_paper::report::chart_trades::JournaledTrades,
    market_read: LatestRead<MarketRead>,
    /// The in-flight history-folder import, if any; resolved by
    /// [`Self::settle`]'s poll. Imports copy — the picked folder keeps its
    /// files.
    import_rx: quantick_platform::dialog::DialogSlot,
}

impl Read for MarketRead {
    type Found = FoundTrades;
    fn run(&self) -> FoundTrades {
        Self::run(self)
    }
}

impl Deref for PaperAccount {
    type Target = Core;

    fn deref(&self) -> &Core {
        &self.core
    }
}

// How the tab's paper (`quantick_session::paper::TabPaper`) reaches the
// money path inside this host.
impl std::borrow::Borrow<Core> for PaperAccount {
    fn borrow(&self) -> &Core {
        &self.core
    }
}

impl std::borrow::BorrowMut<Core> for PaperAccount {
    fn borrow_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

impl PaperAccount {
    /// The host around `core`: an account already journaling to its folder,
    /// with this run's launch hooks applied by the caller.
    #[must_use]
    pub fn new(core: Core) -> Self {
        Self {
            core,
            journal_written: false,
            report: ReportState::default(),
            journaled: Default::default(),
            import_rx: Default::default(),
            market_read: LatestRead::default(),
        }
    }

    /// An account journaling to `dir`, already resolved from config and
    /// environment, with this run's launch hooks applied.
    #[must_use]
    pub fn with_trades_dir(dir: PathBuf) -> Self {
        #[cfg(feature = "harness")]
        {
            let var = quantick_feed::hooks::captured::var;
            let demo = var("QUANTICK_PAPER_DEMO").is_some_and(|value| value == "1");
            Self::with_trades_dir_and_hooks(dir, var("QUANTICK_PAPER_RISK").as_deref(), demo)
        }
        #[cfg(not(feature = "harness"))]
        {
            Self::new(Core::with_trades_dir(dir))
        }
    }

    /// An account journaling to `dir` with optional launch hooks applied; a
    /// refused risk specification is logged.
    #[must_use]
    pub fn with_trades_dir_and_hooks(dir: PathBuf, risk: Option<&str>, demo: bool) -> Self {
        let core = Core::with_trades_dir(dir);
        let (core, rejected) = core.with_launch_hooks(risk, demo);
        if let Some(rejected) = rejected {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_RISK_HOOK_REJECTED",
                value = %rejected.value,
                action = "risk_left_off",
                "{}",
                quantick_paper::risk_sizing::HookRejected::GRAMMAR
            );
        }
        Self::new(core)
    }
}

/// The edits the ticket and the strategy editor make, by name: this host
/// lends the account for reading only, so each change is one of these.
impl PaperAccount {
    pub fn set_pnl_primary(&mut self, primary: quantick_paper::pnl::PnlPrimary) {
        self.core.set_pnl_primary(primary);
    }

    pub fn pick_pnl(&mut self, pick: quantick_paper::pnl::PnlPick) {
        self.core.pick_pnl(pick);
    }

    pub fn apply_risk_draft(&mut self, draft: quantick_paper::risk_sizing::RiskDraft) {
        self.core.apply_risk_draft(draft);
    }

    pub fn choose_exit(&mut self, exit: quantick_paper::account::ExitChoice) {
        self.core.choose_exit(exit);
    }

    pub fn add_order_strategy(&mut self, strategy: OrderStrategy) -> usize {
        self.core.add_order_strategy(strategy)
    }

    pub fn remove_order_strategy(&mut self, index: usize) -> Option<OrderStrategy> {
        self.core.remove_order_strategy(index)
    }

    pub fn order_strategy_mut(&mut self, index: usize) -> Option<&mut OrderStrategy> {
        self.core.order_strategy_mut(index)
    }
}

impl PaperAccount {
    /// Drain whatever the export and import threads finished, once a frame
    /// before the report window paints, and re-read the report if a close
    /// reached the journal through a core call this host does not shadow —
    /// `place_intent` or a strategy's own command, say.
    pub fn settle(&mut self) {
        self.poll_import();
        self.follow_journal();
        let generation = self.report.journal_generation();
        let broker = self.core.session_broker_journal_paths();
        let env = self.core.report_env();
        if let Some(read) = self.journaled.wanted(&env, broker, generation) {
            self.market_read.ask(read);
        }
        if let Some(found) = self.market_read.poll() {
            self.journaled.install(found);
        }
    }

    pub fn follow_journal(&mut self) {
        if self.core.take_journal_changed() {
            self.journal_written = true;
            self.invalidate_history();
        }
    }

    pub fn take_journal_write(&mut self) -> bool {
        self.follow_journal();
        std::mem::take(&mut self.journal_written)
    }

    pub fn invalidate_history(&mut self) {
        let (report, env) = self.report_parts();
        report.journal_changed(&env);
    }

    /// Point the journal somewhere new, in-session — the panel's folder
    /// picker. Files already written stay exactly where they are; the next
    /// close opens a new session file under the new folder, and the ledger
    /// and report re-read from the new home.
    /// Pick a ledger row through the transition a row click takes; the
    /// ledger's answer, `None` when the pick moved nothing.
    ///
    /// # Errors
    /// The pick names no row the ledger lists.
    pub fn pick_ledger_trade(
        &mut self,
        pick: Option<quantick_paper::report::chart_trades::ChartPick<'_>>,
    ) -> Result<
        Option<quantick_ui_model::paper_report::LedgerAction>,
        quantick_paper::report::chart_trades::PickRefusal,
    > {
        let (report, env) = self.report_parts();
        report.saved_rows(&env);
        let intent = report.pick(pick, env.live_closes(), env.symbol)?;
        Ok(report.update(intent).ledger)
    }

    /// The closed trades a pane showing `display` marks, and which of them
    /// the ledger picked.
    #[must_use]
    pub fn chart_trades(
        &self,
        display: quantick_chart_interaction::trade_display::TradeDisplay,
    ) -> (
        Vec<quantick_session::trade_scene::ShownTrade<'_>>,
        Option<usize>,
    ) {
        let pick = self.report.chart_pick();
        quantick_session::trade_scene::account_trades(display, &self.core, &self.journaled, pick)
    }

    pub fn set_trades_dir(&mut self, dir: PathBuf) {
        if self.core.set_trades_dir(dir) {
            let (report, env) = self.report_parts();
            report.trades_dir_changed(&env);
        }
    }
}

impl PaperAccount {
    /// The report state *and* the environment the account hands it
    /// (`quantick_paper::PaperAccount::report_env`), together.
    ///
    /// Together deliberately. Every method on the state that reads the
    /// session takes the env, so a caller needs both at once - and asking
    /// for them one at a time would borrow the whole host twice.
    /// Destructuring is what makes the two borrows visibly disjoint: the
    /// env borrows the account, the state is the window's own.
    pub fn report_parts(&mut self) -> (&mut ReportState, ReportEnv<'_>) {
        let Self { report, core, .. } = self;
        (report, core.report_env())
    }
}

/// The report half of the tab's desk: the report and the ledger are this
/// host's state, so it answers them; every trade call is `TradeDesk`'s own
/// over the tab's paper that holds this account.
impl DeskReport for PaperAccount {
    fn report_change(&mut self, change: Option<ReportChange>, tz: TzOffset) -> ReportReadout {
        let (report, env) = self.report_parts();
        report.change(change, tz, &env)
    }
    fn reset_report(&mut self) {
        let (report, env) = self.report_parts();
        report.reset(&env);
    }
    fn show_report(&mut self, report: PreparedReport) {
        let intent = quantick_ui_model::paper_report::Intent::Scoped(Box::new(report));
        self.report.update(intent);
    }
    fn selected_trade_index(&self) -> Option<usize> {
        self.report.selected_trade()
    }
    fn ledger_view(&mut self, change: &LedgerViewChange) -> (LedgerView, bool) {
        self.report_parts().0.ledger_view(change)
    }
}

impl ReportingAccount for PaperAccount {}

/// The trades folder and every file any tab is still journaling to.
pub fn journal_scope<S>(
    tabs: &quantick_workspace::arrangement::Arrangement<quantick_session::tab::Tab<S>>,
) -> quantick_paper::report::session_edit::JournalScope
where
    S: quantick_session::tab_shell::TabShell,
    S::Desk: quantick_session::pane_live_trade::PrintPaper<Account = PaperAccount>,
{
    let active = &*tabs[tabs.active_index()].paper;
    quantick_session::paper::journal_scope(active, tabs.iter().map(|tab| &*tab.paper))
}

/// Share close notifications before the dock reads its tab's cached ledger.
pub fn follow_journals<S>(
    tabs: &mut quantick_workspace::arrangement::Arrangement<quantick_session::tab::Tab<S>>,
) where
    S: quantick_session::tab_shell::TabShell,
    S::Desk: quantick_session::pane_live_trade::PrintPaper<Account = PaperAccount>,
{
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
pub fn apply_journal_edit_across<S>(
    tabs: &mut quantick_workspace::arrangement::Arrangement<quantick_session::tab::Tab<S>>,
    edit: &quantick_paper::report::session_edit::JournalEdit,
) -> Result<
    quantick_paper::report::session_edit::JournalEditOutcome,
    quantick_paper::report::session_edit::SessionEditError,
>
where
    S: quantick_session::tab_shell::TabShell,
    S::Desk: quantick_session::pane_live_trade::PrintPaper<Account = PaperAccount>,
{
    use quantick_paper::report::session_edit::{apply_journal_edit, edit_toast};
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
