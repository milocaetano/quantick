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
    /// The row that clears the kill switch has the button down on it.
    Route(quantick_paper::route::RoutePress),
}

/// Everything `handle_chart_input` needs from the frame, gathered by the
/// caller so this module never reads raw input state itself: the desk's
/// `ChartFrame` in the window's types, whose fields document each value,
/// plus the price scale the desk reads through.
pub struct ChartInput<'a> {
    pub pane: usize,
    pub tape: bool,
    pub chart: egui::Rect,
    pub aim_area: egui::Rect,
    pub scale: Option<&'a PriceScale>,
    pub pointer: Option<egui::Pos2>,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub primary_released: bool,
    pub click: quantick_paper::desk::ClickPass,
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
        #[cfg_attr(not(any(feature = "harness", test)), allow(clippy::let_and_return))]
        let host = Self {
            paper: TabPaper::new(crate::paper_account::with_trades_dir(dir)),
            report_window: crate::paper_report::ReportWindow::default(),
        };
        #[cfg(any(feature = "harness", test))]
        let host = host.with_launch_hooks();
        host
    }

    /// Arm the report window's wheel probe (`QUANTICK_REPORT_SCROLL`).
    #[cfg(any(feature = "harness", test))]
    pub(crate) fn arm_report_scroll_probe(&mut self, value: &str) {
        self.report_window.arm_scroll_probe(value);
    }

    /// Feed the armed wheel probe's input for this frame.
    #[cfg(any(feature = "harness", test))]
    pub(crate) fn push_report_scroll_probe(&mut self, input: &mut eframe::egui::RawInput) {
        self.report_window
            .push_scroll_probe(&self.paper.account().report, input);
    }

    /// The ticket's capture hooks, applied over the defaults: the staged
    /// bracket, the forced previews, the order ladder demo, the strategy
    /// editor and the ruler notches. Compiled only with the scenario harness
    /// (or under test).
    #[cfg(any(feature = "harness", test))]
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
        self.paper.account_mut().follow_journal();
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
            self.paper.account_mut().report.symbol_changed();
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

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<buy|sell>[@<0..1>]`: the cmd-trading preview painted with nobody at the keyboard: the
    /// dashed line out to the axis, the side/kind/qty label riding beside the cursor and the gutter
    /// price chip. The held modifier is one input a capture run cannot supply (the ParkedHand rule)
    /// — and since the label follows the pointer, so is the pointer's **x**: `buy@0.15` parks the
    /// aim a sixth of the way in, `sell@0.9` next to the axis, and a bare `buy` keeps the old
    /// mid-band park. A stated fraction wins over a real pointer that happens to be over the
    /// window; the y still comes from the real hand when there is one. A forced aim **paints but
    /// never places** — a run with nobody at the keyboard is holding no modifier, so a stray click
    /// during one must not write orders into a journal, and no hand cursor is shown for it. Needs
    /// prints on the tape for a mark — pair with a live feed or `QUANTICK_PAPER_DEMO=1`.
    "QUANTICK_CMD_PREVIEW",
    /// `=<rungs>`: rests 1–4 rungs on the **first print**, each a buy limit below and a sell limit
    /// above the mark at 6 bp × rung, so an order tag stays on screen whichever way the tape moves
    /// (the demo's own order sits too far out to photograph). Placement is
    /// `quantick_paper::account::capture_orders`'s. Pair with `QUANTICK_PAPER_ORDER_HOVER=1`;
    /// `QUANTICK_TRADES_DIR` at scratch.
    "QUANTICK_PAPER_ORDERS",
    /// `=1`: dresses every `QUANTICK_PAPER_ORDERS` rung with a stop and target 15 bp either side of
    /// its own price: a working order's dashed **bracket** legs, chips and `SL`/`TP` tags, which a
    /// script cannot drag into being (ParkedHand). With `QUANTICK_PAPER_ORDER_HOVER=1` one capture
    /// holds every bracket state.
    "QUANTICK_PAPER_ORDER_BRACKET",
    /// `=1`: every resting order's in-plot tag in its **open** form (`#3 BUY LMT 2 @ 95.0` with the
    /// ✕), and every bracket leg's; also the lock marks' plates and tags. At rest each tag is a
    /// compact pill and only opens under the pointer, so the full statement is otherwise
    /// unreachable from a scripted run (ParkedHand). Pair with `QUANTICK_PAPER_ORDERS`. Since the
    /// bracket work it also **parks a hand** on the first order line the pane can show, because the
    /// `SL`/`TP` handles are drawn only where a pointer actually is. Why a capture can show tags
    /// but no handles: the parked hand only lands on the pane that *takes* paper input — the one
    /// under the pointer, else the focused one — so the handles need that pane's price range to
    /// contain an order. On BTCUSDT the flow pane autoscales to ~5 bp while `QUANTICK_PAPER_ORDERS`
    /// rests its first rung at 6 bp, which puts the order just outside it; the context pane's wider
    /// range shows it. There is no hook for *which* pane is focused, so this is the one state here
    /// still easier to reach with a real pointer than without.
    "QUANTICK_PAPER_ORDER_HOVER",
    /// `=<notches>`: how many notches the paper ruler stands from the aim, at most 200: the stop
    /// distance `QUANTICK_PAPER_RISK` sizes from. Unset or unreadable leaves it at 0
    "QUANTICK_PAPER_RULER_TICKS",
    /// `=1`: the **exit-strategy editor** open on the first frame: the list of named ladders on the
    /// left, the open one's rungs (share %, gain, loss in ticks) on the right, and the line that
    /// says why an unfinished ladder cannot be used. It is a window, drawn from the app's own frame
    /// rather than from the Trading tab that opens it, so this hook reaches it whatever the dock is
    /// showing and whether it is showing at all — which is also why it is a window in the first
    /// place. Reaching it by hand needs a click on `Edit…` in the ticket, which a scripted run has
    /// no hand for (the ParkedHand rule). Pair with `QUANTICK_PAPER_STATE` at a scratch path: the
    /// editor saves on close, and a capture must not rewrite the trader's own ladders.
    "QUANTICK_PAPER_STRATEGY_EDITOR"
];
