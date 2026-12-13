//! Renderer-independent readback of a filtered performance report.
use super::calendar::{DayListError, DaySet};
use super::{HistoryRow, ReportPeriod, ReportView, SourceSelection};
use crate::format::PositionSummary;
use crate::rates::Currency;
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
    Merge(Option<Currency>),
}

/// A report edit as a caller words it. [`apply`] checks it against the journal
/// and the report it would cut, so every surface refuses the same edits.
pub enum ReportEdit {
    /// Read the report back without changing it.
    Inspect,
    Sources(SourceSelection),
    /// ISO days set outright; none clears them.
    Days(Vec<String>),
    /// A pill label in any case, or a typed span such as `2d`.
    Period(String),
    /// Symbol folders some journal holds; none reads them all.
    Symbols(Vec<String>),
    /// A currency code on offer to merge in; `None` reads per asset.
    Merge(Option<String>),
}

/// Why [`apply`] refused an edit; the report is left as it was.
#[derive(Debug)]
pub enum ReportRefusal {
    InvalidDates(DayListError),
    InvalidPeriod,
    UnknownSymbol {
        symbol: String,
        known: Vec<String>,
    },
    InvalidCurrency {
        code: String,
        offered: Vec<Currency>,
    },
}

impl ReportRefusal {
    /// The stable code a caller branches on.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidDates(_) => "invalid_dates",
            Self::InvalidPeriod => "invalid_period",
            Self::UnknownSymbol { .. } => "unknown_symbol",
            Self::InvalidCurrency { .. } => "invalid_currency",
        }
    }
}

impl std::fmt::Display for ReportRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDates(error) => error.fmt(f),
            Self::InvalidPeriod => f.write_str("Choose a report preset or a positive duration."),
            Self::UnknownSymbol { symbol, .. } => write!(f, "no journal holds {symbol}"),
            Self::InvalidCurrency { code, .. } => write!(f, "{code} is not on offer"),
        }
    }
}

/// The longest period text read; a longer one is refused unread.
const MAX_PERIOD_LEN: usize = 16;

/// Check `edit` against the journal folder `dir` and run it through `change`,
/// the host's report (`None` only reads it back). A merge is tried on the cut
/// itself, since only that knows the currencies on offer, and undone if refused.
pub fn apply(
    edit: ReportEdit,
    dir: &Path,
    mut change: impl FnMut(Option<ReportChange>) -> ReportReadout,
) -> Result<ReportReadout, ReportRefusal> {
    let change_to = match edit {
        ReportEdit::Inspect => None,
        ReportEdit::Sources(sources) => Some(ReportChange::Sources(sources)),
        ReportEdit::Days(days) => Some(ReportChange::Days(
            DaySet::parse_list(&days).map_err(ReportRefusal::InvalidDates)?,
        )),
        ReportEdit::Period(text) => {
            let period = (text.len() <= MAX_PERIOD_LEN)
                .then(|| {
                    ReportPeriod::PILLS
                        .into_iter()
                        .find(|preset| preset.label().eq_ignore_ascii_case(&text))
                        .or_else(|| super::parse_period(&text).map(ReportPeriod::Custom))
                })
                .flatten()
                .ok_or(ReportRefusal::InvalidPeriod)?;
            Some(ReportChange::Period(period))
        }
        ReportEdit::Symbols(symbols) => {
            let known = super::journals::symbols(dir);
            if let Some(symbol) = symbols.iter().find(|symbol| !known.contains(symbol)) {
                let symbol = symbol.clone();
                return Err(ReportRefusal::UnknownSymbol { symbol, known });
            }
            Some(ReportChange::Symbols(symbols.into_iter().collect()))
        }
        ReportEdit::Merge(None) => Some(ReportChange::Merge(None)),
        ReportEdit::Merge(Some(code)) => {
            let before = change(None).merge.request;
            let currency = Currency::new(&code);
            let view = change(Some(ReportChange::Merge(currency.clone())));
            if currency.is_some_and(|currency| view.merge.currencies.contains(&currency)) {
                return Ok(view);
            }
            change(Some(ReportChange::Merge(before)));
            let offered = view.merge.currencies;
            return Err(ReportRefusal::InvalidCurrency { code, offered });
        }
    };
    Ok(change(change_to))
}

/// Owned inspection of the current report without exposing its trade rows.
#[derive(Default)]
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

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod snapshot_tests;
