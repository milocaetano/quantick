//! The written report — the harness's own, because no renderer for
//! [`PerformanceReport`] exists outside the desktop app.
//!
//! # The one rule
//!
//! A ratio whose denominator does not exist prints [`NOT_AVAILABLE`], never
//! zero. `sim::report` is careful to hand these out as `None` — profit factor
//! with no losing trade, expectancy with no trade at all — and a renderer
//! that turned `None` into `0` would undo that care and tell a trader a
//! strategy broke even when it never traded.
//!
//! The same rule covers the whole-session facts: a day with no closed trade
//! says so instead of printing a page of zeros, and a position still open at
//! the last print is named rather than folded into the numbers.

use std::fmt::Write as _;

use quantick_engine::Side;
use quantick_sim::PerformanceReport;
use quantick_trading::ExitReason;
use rust_decimal::Decimal;

use crate::run::{Anomalies, RunOutcome, SessionRun};

/// What an absent ratio prints. Not `0`, not `-`, not an empty cell.
pub const NOT_AVAILABLE: &str = "n/a";

/// Decimal places every figure is shown at. Points on B3 index futures are
/// whole numbers, so two places is enough for the ratios and never turns a
/// price into a wall of digits.
const DISPLAY_PLACES: u32 = 2;
/// Column widths of the two-metrics-per-line block: label, value, label,
/// value. Kept as constants because eight `writeln!` calls have to agree for
/// the block to read as a table at all.
const LABEL_WIDTH: usize = 18;
const VALUE_WIDTH: usize = 16;

/// The full run: a header, one block per session, then the aggregate.
#[must_use]
pub fn render_run(outcome: &RunOutcome) -> String {
    let mut out = String::with_capacity(1024 + outcome.sessions.len() * 512);
    let _ = writeln!(
        out,
        "strategy {} · bars {} · {} session(s)",
        outcome.strategy,
        outcome.spec.summary(),
        outcome.sessions.len()
    );
    let _ = writeln!(out, "{}", outcome.limit_fills.describe());
    for session in &outcome.sessions {
        out.push('\n');
        out.push_str(&render_session(session));
    }
    out.push('\n');
    out.push_str(&render_aggregate(outcome));
    out
}

/// One session's block.
#[must_use]
pub fn render_session(run: &SessionRun) -> String {
    let mut out = String::with_capacity(512);
    let _ = writeln!(
        out,
        "{}  —  {} prints · {} bars · {} trades",
        run.label, run.prints, run.bars, run.report.trades
    );
    if run.report.trades == 0 {
        let _ = writeln!(
            out,
            "  no closed trade — nothing to measure (the metrics are omitted, not zero)"
        );
    } else {
        push_metrics(&mut out, &run.report);
    }
    push_anomalies(&mut out, &run.anomalies);
    if let Some((side, quantity)) = run.open_at_end {
        let held = match side {
            Side::Buy => "long",
            Side::Sell => "short",
        };
        let _ = writeln!(
            out,
            "  {held} {} still open at the last print — excluded from the metrics \
             above, because no print proves its exit",
            quantity.normalize()
        );
    }
    if run.resting_at_end > 0 {
        let _ = writeln!(
            out,
            "  {} entry order(s) still resting at the last print — never filled, \
             never cancelled; the recording ended first",
            run.resting_at_end
        );
    }
    out
}

/// The aggregate over every session, plus the spread the aggregate hides.
#[must_use]
pub fn render_aggregate(outcome: &RunOutcome) -> String {
    let spread = &outcome.distribution;
    let mut out = String::with_capacity(512);
    let _ = writeln!(
        out,
        "all sessions  —  {} session(s) · {} trades",
        spread.sessions, outcome.aggregate.trades
    );
    if outcome.aggregate.trades == 0 {
        let _ = writeln!(
            out,
            "  no closed trade in the whole run — nothing to measure (metrics omitted, not zero)"
        );
    } else {
        push_metrics(&mut out, &outcome.aggregate);
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{} up · {} down · {} flat",
            "sessions", spread.up, spread.down, spread.flat,
        );
        if spread.without_trades > 0 {
            let _ = writeln!(
                out,
                "  {} session(s) produced no closed trade",
                spread.without_trades
            );
        }
        push_extreme(&mut out, "best ", spread.best.as_ref());
        push_extreme(&mut out, "worst", spread.worst.as_ref());
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{}",
            "median session",
            maybe_signed(spread.median_net)
        );
    }
    push_anomalies(&mut out, &outcome.anomalies);
    if spread.open_at_end > 0 {
        let _ = writeln!(
            out,
            "  {} session(s) ended holding a position — those trades are in no report",
            spread.open_at_end
        );
    }
    out
}

fn push_extreme(out: &mut String, label: &str, extreme: Option<&(String, Decimal)>) {
    let _ = match extreme {
        Some((session, net)) => writeln!(
            out,
            "  {label:<LABEL_WIDTH$}{:<VALUE_WIDTH$}{session}",
            signed(*net)
        ),
        None => writeln!(out, "  {label:<LABEL_WIDTH$}{NOT_AVAILABLE}"),
    };
}

/// The metric block shared by a session and the aggregate.
fn push_metrics(out: &mut String, report: &PerformanceReport) {
    let mut row = |left_label: &str, left: String, right_label: &str, right: String| {
        let _ = writeln!(
            out,
            "  {left_label:<LABEL_WIDTH$}{left:<VALUE_WIDTH$}{right_label:<LABEL_WIDTH$}{right}"
        );
    };
    // Every metric below reads a trade after its fees; this line is where
    // the gross and the fees that made the net are shown.
    row(
        "gross points",
        signed(report.gross_points()),
        "fees",
        decimal(report.fees_points),
    );
    row(
        "net points",
        signed(report.net_points),
        "max drawdown",
        decimal(report.max_drawdown_points),
    );
    row(
        "expectancy",
        maybe_signed(report.expectancy_points),
        "profit factor",
        maybe(report.profit_factor),
    );
    row(
        "win rate",
        percent(report.win_rate_pct),
        "payoff ratio",
        maybe(report.payoff_ratio),
    );
    // `sim::report` hands the losing side out as a *magnitude* — `avg_loss`
    // is `gross_loss / losses`, `largest_loss` is the worst trade's size,
    // both ≥ 0. Printing those through `signed` would put a `+` in front of
    // a loss, which is the most misleading thing this renderer could do, so
    // the four sizes print unsigned and let their labels carry direction.
    row(
        "avg win",
        maybe(report.avg_win),
        "avg loss",
        maybe(report.avg_loss),
    );
    row(
        "largest win",
        decimal(report.largest_win),
        "largest loss",
        decimal(report.largest_loss),
    );
    row(
        "wins / losses",
        format!("{} / {}", report.wins, report.losses),
        "scratches",
        report.scratches.to_string(),
    );
    row(
        "longs",
        format!(
            "{} ({})",
            report.long.trades,
            signed(report.long.net_points)
        ),
        "shorts",
        format!(
            "{} ({})",
            report.short.trades,
            signed(report.short.net_points)
        ),
    );
    row(
        "avg duration",
        duration(report.avg_duration_ms),
        "recovery factor",
        maybe(report.recovery_factor),
    );
    if !report.by_exit_reason.is_empty() {
        let exits: Vec<String> = report
            .by_exit_reason
            .iter()
            .map(|reason| {
                format!(
                    "{} {} ({})",
                    exit_label(reason.reason),
                    reason.trades,
                    signed(reason.net_points)
                )
            })
            .collect();
        let _ = writeln!(out, "  {:<LABEL_WIDTH$}{}", "exits", exits.join(" · "));
    }
}

fn push_anomalies(out: &mut String, anomalies: &Anomalies) {
    if anomalies.is_clean() && anomalies.cancels.is_empty() && anomalies.late_prints == 0 {
        return;
    }
    let detail = |counts: &std::collections::BTreeMap<&'static str, u64>| {
        counts
            .iter()
            .map(|(code, count)| format!("{code} {count}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !anomalies.rejected.is_empty() {
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{} ({})",
            "rejections",
            anomalies.rejections(),
            detail(&anomalies.rejected)
        );
    }
    if !anomalies.brackets_dropped.is_empty() {
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{} ({})",
            "brackets dropped",
            anomalies.dropped_brackets(),
            detail(&anomalies.brackets_dropped)
        );
    }
    if !anomalies.cancels.is_empty() {
        // Not a refusal: the retest policy's self-cancels land here, and a
        // zero-trade run with a hundred `price_touched` rows is a policy
        // that kept declining, not a tape with no cuts.
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{} ({})",
            "order cancels",
            anomalies.cancellations(),
            detail(&anomalies.cancels)
        );
    }
    if !anomalies.bar_rule.is_empty() {
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{} ({})",
            "bar rule",
            anomalies.bar_rule_prints(),
            detail(&anomalies.bar_rule)
        );
    }
    if anomalies.late_prints > 0 {
        let _ = writeln!(
            out,
            "  {:<LABEL_WIDTH$}{}",
            "late prints", anomalies.late_prints
        );
    }
}

fn exit_label(reason: ExitReason) -> &'static str {
    reason.as_str()
}

/// A decimal at two places, trailing zeros trimmed.
fn decimal(value: Decimal) -> String {
    value.round_dp(DISPLAY_PLACES).normalize().to_string()
}

/// As [`decimal`], with an explicit `+` on positives so a column of results
/// reads at a glance.
fn signed(value: Decimal) -> String {
    let text = decimal(value);
    if value > Decimal::ZERO {
        format!("+{text}")
    } else {
        text
    }
}

fn maybe(value: Option<Decimal>) -> String {
    value.map_or_else(|| NOT_AVAILABLE.to_owned(), decimal)
}

fn maybe_signed(value: Option<Decimal>) -> String {
    value.map_or_else(|| NOT_AVAILABLE.to_owned(), signed)
}

fn percent(value: Option<Decimal>) -> String {
    value.map_or_else(|| NOT_AVAILABLE.to_owned(), |v| format!("{}%", decimal(v)))
}

/// `1h 02m`, `3m 07s`, `450ms` — or `n/a` when there is no duration to
/// average.
fn duration(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return NOT_AVAILABLE.to_owned();
    };
    let (sign, ms) = if ms < 0 { ("-", -ms) } else { ("", ms) };
    let seconds = ms / 1_000;
    let (hours, minutes, secs) = (seconds / 3_600, (seconds % 3_600) / 60, seconds % 60);
    if hours > 0 {
        format!("{sign}{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{sign}{minutes}m {secs:02}s")
    } else if seconds > 0 {
        format!("{sign}{secs}s")
    } else {
        format!("{sign}{ms}ms")
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod report_tests;
