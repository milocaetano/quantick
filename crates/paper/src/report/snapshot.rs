//! Renderer-independent readback of a filtered performance report.
use super::calendar::DaySet;
use super::{HistoryRow, ReportPeriod, ReportView, SourceSelection};
use crate::format::PositionSummary;
use quantick_sim::PerformanceReport;
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;
use std::path::{Path, PathBuf};

pub struct ReportSnapshot<'a> {
    pub symbol: Option<&'a str>,
    pub source: SourceSelection,
    pub window: ReportWindow,
    pub hidden_outside: usize,
    pub hidden_by_source_or_scope: usize,
    pub rows: &'a [HistoryRow],
    pub report: &'a PerformanceReport,
}

/// Edits available to report hosts. Inspection passes no change.
pub enum ReportChange {
    Sources(SourceSelection),
    /// Set the picked days outright; an empty set clears them.
    Days(DaySet),
    Period(ReportPeriod),
    /// The symbols the report reads; empty reads them all.
    Symbols(std::collections::BTreeSet<String>),
    /// Merge every curve into one currency; `None` reads per asset.
    Merge(Option<quantick_trading::Currency>),
}

/// Owned inspection of the current report without exposing its trade rows.
pub struct ReportReadout {
    /// The picked days in force; empty when the period is.
    pub days: DaySet,
    pub open: bool,
    pub loaded: bool,
    pub source: SourceSelection,
    pub symbol: Option<String>,
    /// The symbols chosen; empty reads every symbol.
    pub symbols: Vec<String>,
    /// The merge in force and what it converted, with the currencies on offer.
    pub merge: super::merge::MergeView,
    pub window: String,
    pub scope: Option<String>,
    pub trade_count: usize,
    pub unreadable_files: usize,
    pub skipped_rows: usize,
    pub net_points: Decimal,
}

impl<'a> ReportSnapshot<'a> {
    pub fn new(symbol: Option<&'a str>, view: &'a ReportView) -> Self {
        Self {
            symbol,
            source: view.source,
            window: if view.days.is_empty() {
                ReportWindow::Period(view.period)
            } else {
                ReportWindow::Dates(view.days.clone())
            },
            hidden_outside: view.hidden_outside,
            hidden_by_source_or_scope: view.hidden_by_source_or_scope,
            rows: &view.rows,
            report: &view.report,
        }
    }
}

/// The picked days supersede the relative period; both cannot apply together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportWindow {
    Dates(DaySet),
    Period(ReportPeriod),
}
impl ReportWindow {
    pub fn label(&self) -> String {
        match self {
            Self::Dates(days) => days.label(),
            Self::Period(period) => period.phrase(),
        }
    }
}

/// The open position as the ledger's top row needs it: the summary, the mark it is
/// valued against, and how long it has been held, as one value so no caller supplies
/// two of the three.
pub struct OpenRow {
    pub summary: PositionSummary,
    /// The price the open points are marked against; `None` before the
    /// first print.
    pub mark_price: Option<Decimal>,
    /// Mark time less open time; `None` when either is unknown. From the tape, not a
    /// clock, so a replay's ages are the recording's.
    pub held_ms: Option<i64>,
    /// Where its trades come from: a live position is never unrecorded.
    pub source: quantick_sim::history::SessionSource,
    /// How its market's prices are written.
    pub prices: crate::format::Prices,
}

/// What the report and the ledger read about their trading session, borrowed for one
/// call: what the host knows and this module cannot learn (no venue, folder or clock).
/// Borrowed, not copied, so a reader never answers for the chart's previous market.
pub struct ReportEnv<'a> {
    /// The chart's instrument. Empty before a market is chosen, which is
    /// why every read of it tests for that rather than assuming a name.
    pub symbol: &'a str,
    /// The journal folder every surface here reads from.
    pub dir: &'a Path,
    /// Journal files this session is still writing, excluded from the history load
    /// because those trades are already in the simulator.
    pub session_journal_paths: &'a [PathBuf],
    /// This session's closed round trips, oldest first — the ledger's live
    /// rows, and the only trades whose fills the tape on screen can prove.
    pub session_trades: &'a [ClosedTrade],
    /// Where each of those trades was journaled, index-aligned with them.
    pub session_trade_at: &'a [Option<crate::report::sessions::JournaledTrade>],
    /// The source each of those trades closed under, index-aligned.
    pub session_trade_sources: &'a [quantick_sim::history::SessionSource],
    /// The position still open, if there is one. Gathered by the host
    /// because it takes three reads of a venue this module cannot see.
    pub open: Option<OpenRow>,
    /// How every P&L figure here is worded: the ticket's own reader.
    pub pnl: crate::pnl::PnlReader<'a>,
}

impl<'a> ReportEnv<'a> {
    /// This session's closes, as the ledger's cut stretches their sessions'
    /// labels with them.
    #[must_use]
    pub fn live_closes(&self) -> super::ledger_state::LiveCloses<'a> {
        super::ledger_state::LiveCloses {
            trades: self.session_trades,
            at: self.session_trade_at,
            sources: self.session_trade_sources,
        }
    }
}
