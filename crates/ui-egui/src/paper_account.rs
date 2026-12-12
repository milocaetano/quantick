//! The paper account's host: what the headless account cannot hold.
//!
//! The account itself — orders, fills, settlement, risk sizing, the journal
//! and the report numbers — is `quantick_paper::PaperAccount`, in a crate
//! below this one so the backtest and a bot drive the same money path the
//! chart does. What stays here is what that crate may not do: it reads no
//! environment, opens no dialog, runs no thread, reads no clock and holds no
//! window state. So this host owns
//!
//! - the two `QUANTICK_PAPER_*` launch hooks, read here and *told* to the
//!   account;
//! - the performance report and the trades ledger's window state, re-read
//!   the moment the account says a close reached the journal;
//! - the import folder picker and the export writer, which need a thread,
//!   and the export's file stamp, which needs the wall clock.
//!
//! The cmd-trading settings and the armed chart click are the desk's
//! (`quantick_paper::desk`), beside the ticket they belong to.
//!
//! It dereferences to the account, so every caller — the ticket, the dock,
//! the control plane — keeps asking `account().place_intent(..)` and the
//! rest of the money path by the names it already used, and it lends the
//! account to the tab's paper (`quantick_session::paper::TabPaper`), which
//! holds it. A print (`PaperTrading::on_trade`) and a chart command re-read
//! the report at once; a close any other core call journals waits for
//! `settle`, run before the report window paints. So the painted report never lags the journal it reads.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;

use quantick_paper::PaperAccount as Core;

mod export;

pub(crate) use quantick_paper::account::{Leg, elide_path, side_word};

/// `=1` runs a fixed sequence of ordinary sim commands driven by print
/// count, so a screenshot or demo run shows every trading surface without
/// a click. The trades are as real as any simulated trade (journaled,
/// listed, painted); point `QUANTICK_TRADES_DIR` somewhere scratch to keep
/// a demo out of your journal.
#[cfg(any(feature = "scenario-harness", test))]
const PAPER_DEMO_ENV: &str = "QUANTICK_PAPER_DEMO";

/// The risk per trade standing up on the first frame, so the derived size,
/// the line under it and the refusal the lock produces are all reachable
/// without a hand. Declared here because the risk is the account's.
#[cfg(any(feature = "scenario-harness", test))]
const PAPER_RISK_ENV: &str = "QUANTICK_PAPER_RISK";

#[cfg(any(feature = "scenario-harness", test))]
crate::hooks::declare_hooks!["QUANTICK_PAPER_DEMO", "QUANTICK_PAPER_RISK"];

/// The paper account, hosted: the headless account and the window-side state
/// that travels with it.
pub struct PaperAccount {
    /// The money path. Reached through `Deref`, so its methods read as this
    /// host's own.
    core: Core,
    /// A close this host has consumed that the other tabs still need to see.
    journal_written: bool,
    /// The performance report and the trades ledger - the reading half of
    /// paper trading, which owns its own state (`paper_report`). Its numbers
    /// are cut in `quantick_paper::report`; this is the window around them.
    pub(crate) report: crate::paper_report::ReportState,
    /// The in-flight export, if any; resolved by [`Self::settle`]'s poll.
    export_rx: Option<std::sync::mpsc::Receiver<Result<(PathBuf, usize), std::io::Error>>>,
    /// The in-flight history-folder import, if any; resolved by
    /// [`Self::settle`]'s poll. Imports copy — the picked folder keeps its
    /// files.
    import_rx: quantick_platform::dialog::DialogSlot,
}

impl Deref for PaperAccount {
    type Target = Core;

    fn deref(&self) -> &Core {
        &self.core
    }
}

impl DerefMut for PaperAccount {
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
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
    /// An account journaling to `dir`, already resolved from config and
    /// environment, with this run's launch hooks applied.
    #[must_use]
    pub(crate) fn with_trades_dir(dir: PathBuf) -> Self {
        let core = Core::with_trades_dir(dir);
        #[cfg(any(feature = "scenario-harness", test))]
        let core = apply_launch_hooks(core);
        Self {
            core,
            journal_written: false,
            report: crate::paper_report::ReportState::default(),
            export_rx: None,
            import_rx: Default::default(),
        }
    }
}

/// The account's capture hooks — the risk standing up and the scripted demo —
/// read here and told to the account, which decides; a refused risk spec is
/// logged. Compiled only with the scenario harness (or under test).
#[cfg(any(feature = "scenario-harness", test))]
fn apply_launch_hooks(core: Core) -> Core {
    let risk = crate::hooks::captured::var(PAPER_RISK_ENV);
    let demo = crate::hooks::captured::var(PAPER_DEMO_ENV).is_some_and(|value| value == "1");
    let (core, rejected) = core.with_launch_hooks(risk.as_deref(), demo);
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
    core
}

impl PaperAccount {
    /// Drain whatever the export and import threads finished, once a frame
    /// before the report window paints, and re-read the report if a close
    /// reached the journal through a core call this host does not shadow —
    /// `place_intent` or a strategy's own command, say.
    pub(crate) fn settle(&mut self) {
        self.poll_export();
        self.poll_import();
        self.follow_journal();
    }

    pub(crate) fn follow_journal(&mut self) {
        if self.core.take_journal_changed() {
            self.journal_written = true;
            self.invalidate_history();
        }
    }

    pub(crate) fn take_journal_write(&mut self) -> bool {
        self.follow_journal();
        std::mem::take(&mut self.journal_written)
    }

    pub(crate) fn invalidate_history(&mut self) {
        let (report, env) = self.report_parts();
        report.journal_changed(&env);
    }

    /// Point the journal somewhere new, in-session — the panel's folder
    /// picker. Files already written stay exactly where they are; the next
    /// close opens a new session file under the new folder, and the ledger
    /// and report re-read from the new home.
    pub(crate) fn set_trades_dir(&mut self, dir: PathBuf) {
        if self.core.set_trades_dir(dir) {
            let (report, env) = self.report_parts();
            report.trades_dir_changed(&env);
        }
    }

    /// Index (into the session's closed trades) of the ledger's selected
    /// trade, for the chart to emphasize; `None` while nothing is selected.
    #[must_use]
    pub(crate) fn selected_trade_index(&self) -> Option<usize> {
        self.core
            .ledger_chart_selection(self.report.selected_trade())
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
    pub(crate) fn report_parts(
        &mut self,
    ) -> (
        &mut crate::paper_report::ReportState,
        crate::paper_report::ReportEnv<'_>,
    ) {
        let Self { report, core, .. } = self;
        (report, core.report_env())
    }
}

#[cfg(test)]
impl PaperAccount {
    /// Test-only: the report state this host holds.
    ///
    /// The report's own tests moved out with the report, and a handful of
    /// them still need a host that journals to a real folder, because they
    /// are about the journal rather than the arithmetic. Reading, not
    /// reaching: the state's fields stay private to its own module, so a
    /// test in `paper_report` gets at them exactly the way that module
    /// does.
    pub(crate) fn report_state(&self) -> &crate::paper_report::ReportState {
        &self.report
    }

    /// Test-only: the report state, mutably.
    pub(crate) fn report_state_mut(&mut self) -> &mut crate::paper_report::ReportState {
        &mut self.report
    }
}

#[cfg(test)]
impl PaperAccount {
    /// Apply a raw simulator command through the normal event funnel
    /// (tests only) — for arranging sim state the UI would need gestures
    /// to reach.
    pub(crate) fn apply_sim_command_for_tests(&mut self, command: quantick_trading::Command) {
        let events = self.core.dispatch(command);
        self.handle_events(events);
    }

    /// Everything the simulator reported, through the account's one funnel
    /// (journal, acknowledgements, the bot buffer), and then the report.
    pub(crate) fn handle_events(&mut self, events: Vec<quantick_trading::VenueEvent>) {
        self.core.handle_events(events);
        self.follow_journal();
    }
}
