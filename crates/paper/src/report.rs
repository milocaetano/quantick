//! The report's numbers: the journal read back, cut to a window, and walked.
//!
//! [`load_history`] reads every session file under the journal folder into one
//! closing-order timeline; [`ReportView::cut`] filters it by source and a period
//! (measured back from the newest trade, never a clock) or picked civil days.
//! The window and its colours stay in `ui-egui`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quantick_sim::history;
/// The report numbers and a session's source, as this module hands them out.
pub use quantick_sim::{PerformanceReport, history::SessionSource};
use quantick_trading::{ClosedTrade, Positions};

use quantick_engine::civil::sanitize_symbol;
use quantick_engine::civil::{CivilDate, DAY_MS, TzOffset};

pub mod chart_trades;
pub mod fit;
pub mod journals;
pub mod layout;
pub mod ledger_state;
pub mod merge;
pub mod positions;
pub mod readout;
pub mod replay_day;
pub mod scope;
pub mod scroll_probe;
pub mod session_edit;
pub mod sessions;
pub mod snapshot;
pub mod sources;

pub use readout::{CellInk, EquityWalk, EquityWalks, ListCell};
pub use sources::SourceSelection;

use sessions::{SessionInfo, SessionKey};

/// One journal row loaded from disk: the trade, the symbol folder it came
/// from, and the session source its file recorded.
#[derive(Clone)]
pub struct HistoryRow {
    pub symbol: String,
    /// `None` — a file from before the source was recorded; the Real view includes
    /// it, since that era *was* live trading.
    pub source: Option<history::SessionSource>,
    pub trade: ClosedTrade,
    /// The session file the row was read from; `None` for a row no file
    /// under the trades folder holds.
    pub session: Option<SessionKey>,
    /// Which trade of that file it is — what its tags are keyed by.
    pub trade_ref: history::TradeRef,
    /// The trader's tags on this trade, from its session file.
    pub tags: Vec<String>,
}

/// Journal rows loaded from disk, each remembering the symbol folder it
/// came from, merged into one closing-order timeline.
pub struct LoadedHistory {
    /// Rows in closing order across every file read.
    pub rows: Vec<HistoryRow>,
    pub files: usize,
    /// Folders that could not be listed, and files that were not readable
    /// quantick-trades files.
    pub unreadable_files: usize,
    /// Rows the parser had to report as unreadable (torn tails and such).
    pub problem_rows: usize,
    /// Every session file read, the excluded live ones included (marked
    /// `live`, their rows left out) so their names and tags are known too.
    pub sessions: BTreeMap<SessionKey, SessionInfo>,
}

impl LoadedHistory {
    pub fn scan_warning(&self) -> Option<String> {
        (self.unreadable_files > 0 || self.problem_rows > 0).then(|| {
            format!(
                "{} file(s) or folder(s) unreadable, {} row(s) skipped - counted, never silently dropped.",
                self.unreadable_files, self.problem_rows,
            )
        })
    }

    pub fn scan_summary(&self) -> String {
        format!(
            "Loaded history total · {} trade(s), {} journal file(s) checked",
            positions::of_rows(&self.rows).len(),
            self.files
        )
    }
}

/// Execution origin and feed filters. The legacy `Real` identifier means
/// simulator-on-live-feed; broker executions have their own explicit filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFilter {
    Broker,
    Simulator,
    /// Live sessions, plus files from before the source was recorded.
    Real,
    /// Replay-driven practice sessions only.
    Replay,
    All,
}

impl SourceFilter {
    /// Every filter, in pill order.
    pub const PILLS: [Self; 5] = [
        Self::Broker,
        Self::Simulator,
        Self::Real,
        Self::Replay,
        Self::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Broker => "Broker",
            Self::Simulator => "Simulator",
            Self::Real => "Sim live",
            Self::Replay => "Replay",
            // Not "All": the period pills own that word on the same row.
            Self::All => "All sources",
        }
    }

    pub fn hover(self) -> &'static str {
        match self {
            Self::Broker => "executions sent to the broker, including DEMO and REAL accounts",
            Self::Simulator => "simulator trades on live and replay feeds",
            Self::Real => "simulator sessions on a live feed, including legacy simulator files",
            Self::Replay => "practice sessions driven by a market-replay recording",
            Self::All => "broker and simulator history, identified separately",
        }
    }

    /// Whether a row with this recorded source belongs to the filter.
    pub fn admits(self, source: Option<history::SessionSource>) -> bool {
        match self {
            Self::Broker => matches!(source, Some(history::SessionSource::Broker(_))),
            Self::Simulator => !matches!(source, Some(history::SessionSource::Broker(_))),
            // Exhaustive on purpose: a new source variant must say where it belongs
            // rather than fall into the real track record.
            Self::Real => match source {
                None | Some(history::SessionSource::Live) => true,
                Some(history::SessionSource::Replay) => false,
                Some(history::SessionSource::Broker(_)) => false,
            },
            Self::Replay => source == Some(history::SessionSource::Replay),
            Self::All => true,
        }
    }
}

/// The symbol folders under the history dir, for the report's combo box; a dot
/// folder (deleted sessions) is no symbol.
pub fn list_symbol_folders(dir: &Path) -> Vec<String> {
    symbol_folders(dir, &mut 0)
        .iter()
        .filter_map(|folder| folder.file_name()?.to_str().map(str::to_owned))
        .collect()
}

/// The paths in `dir`, sorted. A missing folder holds none; any other
/// failure to list it adds to `unreadable`.
fn paths_in(dir: &Path, unreadable: &mut usize) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            *unreadable += usize::from(error.kind() != std::io::ErrorKind::NotFound);
            return Vec::new();
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(_) => *unreadable += 1,
        }
    }
    paths.sort();
    paths
}

/// The symbol folders in `dir`, sorted, counting what could not be read.
fn symbol_folders(dir: &Path, unreadable: &mut usize) -> Vec<PathBuf> {
    let hidden = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
    };
    let mut folders = paths_in(dir, unreadable);
    folders.retain(|path| {
        !hidden(path)
            && path.metadata().map_or_else(
                |error| {
                    *unreadable += usize::from(error.kind() != std::io::ErrorKind::NotFound);
                    false
                },
                |found| found.is_dir(),
            )
    });
    folders
}

/// Read every history file under `dir` (one symbol's folder, or all of
/// them), remembering each row's symbol and session, and leaving out the
/// rows of every path in `exclude` (the live session's own files — their
/// trades are already in the simulator; only their name and tags are read).
/// Missing folders are simply empty, not an error; one that cannot be listed
/// is counted as unreadable. Dot folders (deleted sessions) are never read.
pub fn load_history(dir: &Path, symbol: Option<&str>, exclude: &[PathBuf]) -> LoadedHistory {
    let mut unreadable_files = 0usize;
    let folders = match symbol {
        Some(symbol) => vec![dir.join(sanitize_symbol(symbol))],
        None => symbol_folders(dir, &mut unreadable_files),
    };
    load_folders(dir, folders, unreadable_files, exclude, &|_| true)
}

/// Read every history file of `folders`, symbol folders of `dir` in path
/// order; `unreadable_files` is what finding them already failed to read.
fn load_folders(
    dir: &Path,
    folders: Vec<PathBuf>,
    mut unreadable_files: usize,
    exclude: &[PathBuf],
    keep: &dyn Fn(&Path) -> bool,
) -> LoadedHistory {
    let mut rows = Vec::new();
    let mut files = 0usize;
    let mut problem_rows = 0usize;
    let mut sessions = BTreeMap::new();
    for folder in folders {
        let folder_symbol = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut paths = paths_in(&folder, &mut unreadable_files);
        paths.retain(|path| {
            path.extension()
                .is_some_and(|extension| extension == history::FILE_EXTENSION)
                && keep(path)
        });
        for path in paths {
            let live = exclude.contains(&path);
            let key = SessionKey::of(dir, &path);
            if !live {
                files += 1;
            }
            let parsed = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| history::parse(&text).ok());
            let Some(mut parsed) = parsed else {
                // A live file not yet on disk is not unreadable.
                unreadable_files += usize::from(!live);
                continue;
            };
            let symbol = parsed
                .symbol
                .clone()
                .unwrap_or_else(|| folder_symbol.clone());
            if let Some(key) = &key {
                let info = SessionInfo::of(key.clone(), symbol.clone(), &parsed, live);
                sessions.insert(key.clone(), info);
            }
            if live {
                continue;
            }
            problem_rows += parsed.problems.len();
            let sources = std::mem::take(&mut parsed.sources);
            let refs = parsed.refs();
            let mut tags = std::mem::take(&mut parsed.tags);
            rows.extend(parsed.trades.into_iter().zip(refs).zip(sources).map(
                |((trade, at), source)| HistoryRow {
                    symbol: symbol.clone(),
                    source,
                    session: key.clone(),
                    trade_ref: at,
                    tags: tags.remove(&at).unwrap_or_default(),
                    trade,
                },
            ));
        }
    }
    // A live file the scope left out still names and tags this session's own
    // trades, which the ledger lists whatever the scope; without it Save would
    // replace tags the file holds.
    for path in exclude {
        if let Some(key) = SessionKey::of(dir, path)
            && !sessions.contains_key(&key)
            && let Some(info) = SessionInfo::read(dir, &key, true)
        {
            sessions.insert(key, info);
        }
    }
    // Files are per-session; merge into one closing-order timeline so the
    // drawdown walk is honest across sessions.
    rows.sort_by_key(|row| (row.trade.closed_ms, row.trade.opened_ms));
    LoadedHistory {
        rows,
        files,
        unreadable_files,
        problem_rows,
        sessions,
    }
}

/// The report's period filter, measured back from the newest saved trade
/// in scope, never from a wall clock: a replayed session's trades may be years old.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportPeriod {
    Today,
    Week,
    Month,
    Quarter,
    All,
    /// A typed span (`2d`, `12h`…) in milliseconds back from the anchor —
    /// the text box beside the pills.
    Custom(i64),
}

impl ReportPeriod {
    /// Every fixed period, in pill order; `Custom` rides the text box.
    pub const PILLS: [Self; 5] = [
        Self::Today,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Quarter => "90d",
            Self::All => "All",
            Self::Custom(_) => "custom",
        }
    }

    /// The anchor-relative phrase the support line reads.
    pub fn phrase(self) -> String {
        match self {
            Self::Today => "the newest trade's day".to_owned(),
            Self::Week => "the last 7 days".to_owned(),
            Self::Month => "the last 30 days".to_owned(),
            Self::Quarter => "the last 90 days".to_owned(),
            Self::All => "everything saved".to_owned(),
            Self::Custom(period_ms) => format!("the last {}", fmt_period_ms(period_ms)),
        }
    }

    /// Oldest closing time still inside the period, measured back from
    /// `anchor_ms`; `None` keeps everything. "Today" is the anchor's civil
    /// day in the chart's display timezone, where the user sees midnight.
    pub fn cutoff_ms(self, anchor_ms: i64, tz: TzOffset) -> Option<i64> {
        match self {
            // The same civil day the calendar highlights: one date law for pill and cell.
            Self::Today => Some(CivilDate::from_ms(anchor_ms, tz).start_ms(tz)),
            Self::Week => Some(anchor_ms.saturating_sub(7 * DAY_MS)),
            Self::Month => Some(anchor_ms.saturating_sub(30 * DAY_MS)),
            Self::Quarter => Some(anchor_ms.saturating_sub(90 * DAY_MS)),
            Self::All => None,
            Self::Custom(period_ms) => Some(anchor_ms.saturating_sub(period_ms)),
        }
    }
}

/// Parse a typed period: a positive whole number and a unit — `m`
/// (minutes), `h`, `d`, `w` — any case, blanks tolerated. `None` is a
/// refusal the caller must say out loud, never a silently-empty report.
pub fn parse_period(text: &str) -> Option<i64> {
    let text = text.trim();
    let unit = text.chars().last()?;
    let count = text.get(..text.len() - unit.len_utf8())?.trim_end();
    let count: i64 = count.parse().ok()?;
    if count <= 0 {
        return None;
    }
    let unit_ms: i64 = match unit.to_ascii_lowercase() {
        'm' => 60_000,
        'h' => 3_600_000,
        'd' => 86_400_000,
        'w' => 7 * 86_400_000,
        _ => return None,
    };
    count.checked_mul(unit_ms)
}

/// `45m`, `36h`, `2d`, `1w` — the canonical spelling of a custom period,
/// largest whole unit first.
pub fn fmt_period_ms(period_ms: i64) -> String {
    const MINUTE_MS: i64 = 60_000;
    const HOUR_MS: i64 = 3_600_000;
    // `DAY_MS` is the calendar's, not a local copy: the pills and the
    // month grid measure a day the same way or they are two features.
    const WEEK_MS: i64 = 7 * DAY_MS;
    let (value, unit) = if period_ms % WEEK_MS == 0 {
        (period_ms / WEEK_MS, 'w')
    } else if period_ms % DAY_MS == 0 {
        (period_ms / DAY_MS, 'd')
    } else if period_ms % HOUR_MS == 0 {
        (period_ms / HOUR_MS, 'h')
    } else {
        (period_ms / MINUTE_MS, 'm')
    };
    format!("{value}{unit}")
}

/// The report as filtered for display: the period's trades in closing
/// order, their aggregation, and the anchor the period was measured from.
pub struct ReportView {
    pub period: ReportPeriod,
    pub source: SourceSelection,
    /// The picked days in force. Any day puts the report on absolute dates and
    /// takes the anchor-relative pills out of the cut; none leaves them in charge.
    pub days: calendar::DaySet,
    /// The display timezone the view was cut with — "Today" moves with it,
    /// and so does which civil day a trade closed on.
    pub tz: TzOffset,
    /// Newest closing time in scope — what the period counts back from.
    pub anchor_ms: Option<i64>,
    /// Saved trades the window keeps out: they exist, the filter stops short of them.
    pub hidden_outside: usize,
    /// Loaded trades excluded by the source filter or session/day scope, before the time window.
    pub hidden_by_source_or_scope: usize,
    /// The filtered trades' exits, each still carrying its symbol folder and
    /// session source.
    pub rows: Vec<HistoryRow>,
    /// The positions `rows` came out of: what a "trade" counts.
    pub positions: Positions,
    /// The realized-equity walk over `rows`, cut with the view rather than
    /// re-walked on every frame.
    pub equity: EquityWalks,
    pub report: PerformanceReport,
    /// Each row worded by [`Self::with_pnl`] as `(primary, secondary)`; empty on a bare cut.
    pnl_rows: Vec<(String, String)>,
    /// The net as the headline reads it: primary figure, then secondary.
    pub net_text: (String, String),
    /// The sign of the net's leading figure, which its tile is coloured by.
    pub net_tint: rust_decimal::Decimal,
    /// What the wording above was worded under.
    pnl_key: Option<crate::pnl::PnlKey>,
    /// The merge it was cut under; per asset until [`Self::merged`].
    pub merge: merge::MergeView,
}

impl ReportView {
    /// Cut `history` to one view: the rows the Source filter admits, then
    /// the rows that closed on a picked day when any is picked, or inside
    /// `period` measured back from the newest admitted trade when none is.
    ///
    /// Picked days take over from the period rather than intersecting with it, so a
    /// chosen date never comes back empty because a forgotten pill was cutting too.
    /// The anchor is the newest trade after the Source filter, never a clock.
    #[must_use]
    pub fn cut(
        history: &LoadedHistory,
        period: ReportPeriod,
        source: impl Into<SourceSelection>,
        days: &calendar::DaySet,
        tz: TzOffset,
    ) -> Self {
        Self::cut_scoped(history, period, source, days, tz, None)
    }

    pub fn cut_scoped(
        history: &LoadedHistory,
        period: ReportPeriod,
        source: impl Into<SourceSelection>,
        days: &calendar::DaySet,
        tz: TzOffset,
        scope: Option<&scope::ReportRequest>,
    ) -> Self {
        Self::cut_matching(history, period, source, days, tz, |row, closed_ms| {
            scope.is_none_or(|scope| scope.admits(row, closed_ms, tz))
        })
    }

    /// Apply a journal restriction independently of the currently selected
    /// dates. A position is kept or left out whole: `admits` is asked about
    /// each exit with the position's last exit time, one yes keeps it, and
    /// the period and days read that same time.
    pub fn cut_matching(
        history: &LoadedHistory,
        period: ReportPeriod,
        source: impl Into<SourceSelection>,
        days: &calendar::DaySet,
        tz: TzOffset,
        admits: impl Fn(&HistoryRow, i64) -> bool,
    ) -> Self {
        let source = source.into();
        let sourced: Vec<&HistoryRow> = history
            .rows
            .iter()
            .filter(|row| source.admits(row.source))
            .collect();
        let grouped = positions::of_rows(sourced.iter().copied());
        let in_scope: Vec<_> = grouped
            .all()
            .iter()
            .filter(|position| {
                let closed_ms = position.total.closed_ms;
                position
                    .exits
                    .iter()
                    .any(|&at| admits(sourced[at], closed_ms))
            })
            .collect();
        let hidden_by_source_or_scope = positions::of_rows(&history.rows)
            .len()
            .saturating_sub(in_scope.len());
        let anchor_ms = in_scope.last().map(|position| position.total.closed_ms);
        let cutoff = if days.is_empty() {
            anchor_ms.and_then(|anchor| period.cutoff_ms(anchor, tz))
        } else {
            None
        };
        let kept: Vec<_> = in_scope
            .iter()
            .filter(|position| {
                let closed_ms = position.total.closed_ms;
                (days.is_empty() || days.contains_ms(closed_ms, tz))
                    && cutoff.is_none_or(|cutoff| closed_ms >= cutoff)
            })
            .collect();
        let hidden_outside = in_scope.len().saturating_sub(kept.len());
        let mut exits: Vec<usize> = kept
            .iter()
            .flat_map(|position| position.exits.iter().copied())
            .collect();
        exits.sort_unstable();
        let rows: Vec<HistoryRow> = exits.iter().map(|&at| sourced[at].clone()).collect();
        let trades: Vec<ClosedTrade> = rows.iter().map(|row| row.trade.clone()).collect();
        let positions = positions::of_rows(&rows);
        let report = PerformanceReport::from_positions(&trades, &positions);
        let equity = EquityWalks::single(EquityWalk::of(&rows));
        Self {
            period,
            source,
            days: days.clone(),
            tz,
            anchor_ms,
            hidden_outside,
            hidden_by_source_or_scope,
            rows,
            positions,
            equity,
            report,
            pnl_rows: Vec::new(),
            net_text: (String::new(), String::new()),
            net_tint: rust_decimal::Decimal::ZERO,
            pnl_key: None,
            merge: merge::MergeView::default(),
        }
    }

    /// The support line under the report's filters, stating the window out
    /// loud: a picked range in absolute dates, else the period counted back
    /// from the newest saved trade (never the wall clock), then what it keeps out.
    #[must_use]
    pub fn scope_line(&self) -> String {
        let window = match (self.days.is_empty(), self.anchor_ms) {
            (false, _) => self.days.label(),
            (true, Some(anchor)) => format!(
                "{} up to {} (newest saved trade)",
                self.period.phrase(),
                CivilDate::from_ms(anchor, self.tz).iso()
            ),
            (true, None) => self.period.phrase(),
        };
        let mut text = format!(
            "Applied: {window} · closes in {} · {} · {} trade(s)",
            self.tz.label(),
            self.source.label(),
            self.report.trades
        );
        if self.hidden_outside > 0 {
            let place = if self.days.is_empty() {
                "older saved trade(s) before this window"
            } else {
                "saved trade(s) outside these dates"
            };
            text.push_str(&format!(" - {} {place}", self.hidden_outside));
        }
        if self.hidden_by_source_or_scope > 0 {
            text.push_str(&format!(
                " - {} trade(s) outside the selected source or report scope",
                self.hidden_by_source_or_scope,
            ));
        }
        text
    }
}

#[cfg(test)]
mod tests;

pub mod calendar;
pub mod calendar_scene;
pub mod curve_scene;
pub mod curve_shape;
pub mod ledger_rows;
pub mod metric_rows;
pub mod row_scene;
