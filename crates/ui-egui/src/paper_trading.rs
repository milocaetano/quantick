//! Paper trading: the app-side host of the deterministic `quantick-sim`
//! simulator. UX contract: `docs/ux/paper-trading.md`.
//!
//! Ownership rules this module enforces:
//!
//! - Simulated order state lives *here*, never in the drawings overlay — a
//!   bar-spec change clears annotations, but orders belong to the session.
//! - The simulator taps the exact per-trade ingestion point the bar engine
//!   uses, so live feeds and replay behave identically.
//! - Closed trades are journaled to the history folder the moment they
//!   close, one self-contained CSV row per trade (`quantick_paper::report`
//!   reads them back); nothing else survives a session, and every surface
//!   says "SIM".
//!
//! What this host decides is nothing. The ticket's text, the ruler, the cmd
//! aim and which line or ✕ a press lands on are `quantick_paper::desk`'s
//! functional core, and the money path is the account's; this module paints
//! them, reads the window's input into plain values for the desk, and
//! carries out the command a press comes back with.

use std::path::PathBuf;

use eframe::egui;
use quantick_engine::Trade;
use quantick_session::paper::TabPaper;
// The words every order surface speaks, decided beside the account.
use quantick_paper::format::{kind_word, side_word_upper};

use crate::chart::PriceScale;
// One date law for every trade surface - see `paper_calendar`.
pub(crate) use quantick_paper::account::{Leg, side_word};
use quantick_shell_runtime::paper_account::PaperAccount;
// The desk's values, under the names the app's callers already use.
pub(crate) use quantick_paper::desk::{
    ArmedPlacement, CmdEntryKind, CmdModifier, CmdTradingSettings,
};

// The report and the ledger moved to `paper_report`; these names did not.
// The control plane, the dock and the harness hooks all reach them through
// this module, and a type that changed address because its code did would
// make every one of those callers pay for a move they did not ask for.
pub(crate) use crate::paper_report::LedgerAction;

pub(crate) mod account_route;
mod cmd;
mod input;
mod paint;
pub(crate) mod paint_ctx;
mod strategies;
mod ticket;

/// What the strategy selector calls "no strategy" - the bare order.
const STRATEGY_NONE: &str = "<None>";

/// What the Trading tab asked of its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradingTabAction {
    /// Open the folder picker for where trades are saved — the choice is
    /// app-wide (every tab journals there) and remembered, so the app
    /// owns the dialog and the fan-out.
    PickTradesDir,
}

/// Everything `handle_chart_input` needs from the frame, gathered by the
/// caller so this module never reads raw input state itself: the desk's
/// `ChartFrame` in the window's types, whose fields document each value,
/// plus the price scale the desk reads through.
pub struct ChartInput<'a> {
    pub chart: egui::Rect,
    pub aim_area: egui::Rect,
    pub scale: Option<&'a PriceScale>,
    pub pointer: Option<egui::Pos2>,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub primary_released: bool,
    pub modifiers: egui::Modifiers,
    pub canvas_claimed: bool,
    pub on_chrome: bool,
    pub scroll_y: f32,
    pub middle_pressed: bool,
    pub layer_visible: bool,
}

/// The app-side trading host: the tab's paper (desk and account), the
/// capture hooks, and the paint and widgets around both.
pub struct PaperTrading {
    /// The tab's desk and account, and the decisions that join them
    /// (`quantick_session::paper`). The account is held with the report and
    /// the export threads beside it; everything the ticket, the dock and the
    /// control plane call by name — `market`, `flatten`, the ruler, the risk
    /// read — is the tab's, reached through `Deref`.
    paper: TabPaper<PaperAccount>,
    /// What the report window and the trades ledger keep between frames,
    /// beside the account's report state they paint.
    report_window: crate::paper_report::ReportWindow,
}

impl std::ops::Deref for PaperTrading {
    type Target = TabPaper<PaperAccount>;

    fn deref(&self) -> &Self::Target {
        &self.paper
    }
}

impl std::ops::DerefMut for PaperTrading {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.paper
    }
}

#[cfg(test)]
impl Default for PaperTrading {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl PaperTrading {
    /// A host on a scratch journal folder of its own: tests never journal
    /// into a real documents folder. The app always injects its folder
    /// through [`Self::with_trades_dir`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_trades_dir(test_scratch_dir())
    }
}

impl PaperTrading {
    /// A host journaling to `dir`, already resolved from config and
    /// environment.
    ///
    /// The policy half builds itself: the venue, the journal, the risk hook,
    /// the strategies and the scripted demo are the account's, and this
    /// constructor no longer knows how any of them are made.
    #[must_use]
    pub fn with_trades_dir(dir: PathBuf) -> Self {
        #[cfg_attr(
            not(any(feature = "scenario-harness", test)),
            allow(clippy::let_and_return)
        )]
        let host = Self {
            paper: TabPaper::new(crate::paper_account::with_trades_dir(dir)),
            report_window: crate::paper_report::ReportWindow::default(),
        };
        #[cfg(any(feature = "scenario-harness", test))]
        let host = host.with_launch_hooks();
        host
    }

    /// Arm the report window's wheel probe (`QUANTICK_REPORT_SCROLL`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn arm_report_scroll_probe(&mut self, value: &str) {
        self.report_window.arm_scroll_probe(value);
    }

    /// Feed the armed wheel probe's input for this frame.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn push_report_scroll_probe(&mut self, input: &mut eframe::egui::RawInput) {
        self.report_window
            .push_scroll_probe(&self.paper.account.report, input);
    }

    /// The ticket's capture hooks, applied over the defaults: the staged
    /// bracket, the forced previews, the order ladder demo, the strategy
    /// editor and the ruler notches. Compiled only with the scenario harness
    /// (or under test).
    #[cfg(any(feature = "scenario-harness", test))]
    fn with_launch_hooks(mut self) -> Self {
        let var = quantick_feed::hooks::captured::var;
        let on = |name| var(name).is_some_and(|value| value == "1");
        let (preview, orders, ticks) = (
            var("QUANTICK_CMD_PREVIEW"),
            var("QUANTICK_PAPER_ORDERS"),
            var("QUANTICK_PAPER_RULER_TICKS"),
        );
        self.paper
            .stage_capture(quantick_session::paper::CaptureHooks {
                cmd_preview: preview.as_deref(),
                order_hover: on("QUANTICK_PAPER_ORDER_HOVER"),
                orders: orders.as_deref(),
                bracket: on("QUANTICK_PAPER_ORDER_BRACKET"),
                strategy_editor: on("QUANTICK_PAPER_STRATEGY_EDITOR"),
                ruler_ticks: ticks.as_deref(),
            });
        self
    }

    /// Feed one live print through the simulator and act on what it did.
    pub fn on_trade(&mut self, trade: &Trade) {
        self.paper.on_trade(trade);
        self.paper.account.follow_journal();
    }
}

impl quantick_session::pane_live_trade::PrintPaper for PaperTrading {
    type Account = PaperAccount;
    fn on_print(&mut self, trade: &Trade) {
        self.on_trade(trade);
    }
    fn tab_paper(&mut self) -> &mut TabPaper<Self::Account> {
        &mut self.paper
    }
}

impl quantick_session::tab_shell::TabDesk for PaperTrading {
    /// Follow the app's active symbol: the tab's paper retargets the journal
    /// and the ruler, and an open report starts over on the new instrument.
    fn set_symbol(&mut self, symbol: &str) {
        // The revealed ledger page is left alone: `LedgerPage::of` clamps a
        // page the new history cannot back, and resetting it retired the
        // `QUANTICK_LEDGER_PAGES` hook before its first row was painted.
        if self.paper.set_symbol(symbol) {
            self.paper.account.report.symbol_changed();
        }
    }
}

#[cfg(test)]
/// A journal folder of its own per host under test — tests must never
/// touch a real documents folder, nor see one another's files.
fn test_scratch_dir() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Under the thread's own directory, which removes the whole tree when the
    // test's thread ends. Before this, the folder was named after the process
    // id alone and never removed: a reused pid handed a later run the earlier
    // run's journal, and three tests here failed on it.
    crate::scratch::thread_dir("paper-host").join(NEXT.fetch_add(1, Ordering::Relaxed).to_string())
}

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks![
    "QUANTICK_CMD_PREVIEW",
    "QUANTICK_PAPER_ORDERS",
    "QUANTICK_PAPER_ORDER_BRACKET",
    "QUANTICK_PAPER_ORDER_HOVER",
    "QUANTICK_PAPER_RULER_TICKS",
    "QUANTICK_PAPER_STRATEGY_EDITOR"
];
