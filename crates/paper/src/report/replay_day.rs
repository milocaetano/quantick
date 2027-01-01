//! How one replayed day went: this run's own trades, and whether the day was
//! traded before. A run is one session file; times are the recording's own,
//! never a calendar date.

use std::ops::RangeInclusive;

use quantick_engine::display::display_decimal;
use quantick_trading::ClosedTrade;

use super::sessions::{JournaledTrade, SessionKey};
use super::{HistoryRow, PerformanceReport, SessionSource, load_history};
use crate::account::PaperAccount;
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
        let mut parts = if report.trades == 0 {
            vec!["Day: no trades".to_owned()]
        } else {
            vec![
                format!("Day {} pts", fmt_signed_points(report.net_points)),
                format!("{} trades, {} wins", report.trades, report.wins),
                format!("largest loss {}", display_decimal(report.largest_loss)),
                format!(
                    "largest drop {}",
                    display_decimal(report.max_drawdown_points)
                ),
            ]
        };
        parts.push(
            if self.repeated {
                "repeated"
            } else {
                "first time"
            }
            .to_owned(),
        );
        parts.extend(holes.map(str::to_owned));
        parts.join(" · ")
    }
}

impl PaperAccount {
    /// How the replayed day spanning `day` went for this chart's run. Reads
    /// the market's session files, so a caller keeps the answer.
    #[must_use]
    pub fn day_result(&self, day: RangeInclusive<i64>) -> DayResult {
        let run = (self.journal_path()).and_then(|path| SessionKey::of(self.trades_dir(), path));
        let saved = load_history(self.trades_dir(), Some(self.symbol()), &[]);
        DayResult::count(
            run,
            self.simulator_trades(),
            self.session_trade_at(),
            &saved.rows,
            day,
        )
    }
}

#[cfg(test)]
#[path = "replay_day_tests.rs"]
mod tests;
