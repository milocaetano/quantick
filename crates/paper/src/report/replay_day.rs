//! How one replayed day went: this run's own trades, and whether the day was
//! traded before. A run is one session file; times are the recording's own,
//! never a calendar date.

use std::ops::RangeInclusive;
use std::path::Path;

use quantick_engine::civil::sanitize_symbol;
use quantick_engine::display::display_decimal;
use quantick_trading::ClosedTrade;

use super::sessions::{JournaledTrade, SessionKey};
use super::{HistoryRow, PerformanceReport, SessionSource, load_folders};
use crate::format::fmt_signed_points;

/// One replayed day, read at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayResult {
    pub report: PerformanceReport,
    /// Another run of this market traded inside the day.
    pub repeated: bool,
    /// This run's session file; `None` before its first close.
    pub run: Option<SessionKey>,
    /// The simulator's closes when it was read: what makes it stale.
    pub closes: usize,
    /// A position or order is still open, as the host last told it.
    pub open: bool,
}

impl DayResult {
    /// The closes filed under `run` and opened inside `day`: a joined day's
    /// trade is not the day's. `saved` is the market's journal; `filed` is
    /// index-aligned with `closes`.
    #[must_use]
    pub fn count(
        run: Option<SessionKey>,
        closes: &[ClosedTrade],
        filed: &[Option<JournaledTrade>],
        saved: &[HistoryRow],
        day: RangeInclusive<i64>,
    ) -> Self {
        let own: Vec<ClosedTrade> = closes
            .iter()
            .zip(filed)
            .filter(|(trade, at)| {
                run.is_some()
                    && at.as_ref().map(|at| &at.session) == run.as_ref()
                    && day.contains(&trade.opened_ms)
            })
            .map(|(trade, _)| trade.clone())
            .collect();
        let repeated = saved.iter().any(|row| {
            row.source == Some(SessionSource::Replay)
                && row.session != run
                && day.contains(&row.trade.closed_ms)
        });
        Self {
            report: PerformanceReport::from_trades(&own),
            repeated,
            run,
            closes: closes.len(),
            open: false,
        }
    }

    /// The day on one line, ending in what its file says of its holes.
    #[must_use]
    pub fn line(&self, holes: Option<&str>) -> String {
        let report = &self.report;
        let mut line = match report.trades {
            0 => "Day: no trades".to_owned(),
            trades => format!(
                "Day {} pts · {trades} trades, {} wins · largest loss {} · largest drop {}",
                fmt_signed_points(report.net_points),
                report.wins,
                display_decimal(report.largest_loss),
                display_decimal(report.max_drawdown_points),
            ),
        };
        let history = if self.repeated {
            "repeated"
        } else {
            "not traded before"
        };
        let open = (self.open).then_some("position or order still open, not counted");
        for part in [Some(history), holes, open].into_iter().flatten() {
            line = format!("{line} · {part}");
        }
        line
    }
}

/// The market's saved trades from the session files whose name falls in
/// `named`: a file is named for its first close, so a year of journals is not
/// read on the frame.
pub(crate) fn saved_rows(
    dir: &Path,
    symbol: &str,
    named: RangeInclusive<String>,
) -> Vec<HistoryRow> {
    let started_in = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str());
        let stamp = name.and_then(|name| name.get(..named.start().len()));
        stamp.is_some_and(|stamp| (named.start().as_str()..=named.end()).contains(&stamp))
    };
    let folder = dir.join(sanitize_symbol(symbol));
    load_folders(dir, vec![folder], 0, &[], &started_in).rows
}

#[cfg(test)]
#[path = "replay_day_tests.rs"]
mod tests;
