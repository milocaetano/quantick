//! The loop: one recorded session, print by print, through the real engine.
//!
//! Nothing here is a backtest-flavoured copy of anything. The builder is the
//! chart's builder, the host is the chart's host, the simulator is the one
//! that fills paper trades on screen. What this module adds is the ordering —
//! and the ordering is the whole correctness argument, so it is spelled out
//! in [`run_session`] rather than left to be reconstructed from the code.
//!
//! `quantick_engine::golden::replay` is deliberately **not** used: it returns
//! bars detached from the prints that made them, and the simulator must see
//! every print, in order, interleaved with the bars.

use std::collections::BTreeMap;
use std::path::PathBuf;

use quantick_engine::{BarBuilderDiagnostics, Side};
use quantick_indicators::{IndicatorHost, InstanceId};
use quantick_replay::Session;
use quantick_sim::{PerformanceReport, Simulator};
use quantick_trading::{ClosedTrade, FillCosts, RejectReason, VenueEvent};
use rust_decimal::Decimal;

use crate::fills::LimitFills;
use crate::strategy::{Account, Signals, SimPort, Strategy};
use quantick_engine::bar_registry::BarConfiguration;
use quantick_engine::bar_selection::BarInputAvailability;
use quantick_strategy::runner::StrategyPort;

/// Everything the tape refused, counted rather than swallowed.
///
/// A run that placed a thousand orders and had nine hundred rejected is not a
/// run with a hundred trades; it is a broken rule. Silence about that would
/// be the most expensive kind of dishonesty in this crate, so the counts
/// travel with the report and are printed beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Anomalies {
    /// Commands the simulator refused, by reason code.
    pub rejected: BTreeMap<&'static str, u64>,
    /// Protective prices dropped at fill time — the tape had already run
    /// past the level between the command and the fill — by reason code.
    pub brackets_dropped: BTreeMap<&'static str, u64>,
    /// Orders removed without filling, by reason code. Not a failure: the
    /// retest policy's self-cancels (`price_touched`, `account_occupied`)
    /// land here, and without them a zero-trade run under `--retest-limit`
    /// is indistinguishable from "no cut ever happened".
    pub cancels: BTreeMap<&'static str, u64>,
    /// Prints the bar rule could not cut as it measures, by reason code:
    /// `prints_held_uncut`, a session that never showed a Renko builder its
    /// price step, so every print was held and none cut; `prints_off_grid`,
    /// prints off the step it froze, cut on that step and counted.
    pub bar_rule: BTreeMap<&'static str, u64>,
    /// Prints stamped before one the bar rule already took
    /// (`BarBuilderDiagnostics::late_prints`). Labelled, not a refusal: the
    /// rule still placed them, so they leave a run clean, and a late print
    /// may also be one of `bar_rule`'s, so the two never add up.
    pub late_prints: u64,
}

impl Anomalies {
    /// Total refusals.
    #[must_use]
    pub fn rejections(&self) -> u64 {
        self.rejected.values().sum()
    }

    /// Total dropped protective prices.
    #[must_use]
    pub fn dropped_brackets(&self) -> u64 {
        self.brackets_dropped.values().sum()
    }

    /// Total orders removed without filling.
    #[must_use]
    pub fn cancellations(&self) -> u64 {
        self.cancels.values().sum()
    }

    /// Total prints the bar rule could not cut as it measures.
    #[must_use]
    pub fn bar_rule_prints(&self) -> u64 {
        self.bar_rule.values().sum()
    }

    /// True when the run produced no refusal of any kind and the bar rule
    /// cut every print as it measures. Cancels are not refusals — an order
    /// standing down by its own rule is the rule working — so they do not
    /// dirty a run.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.rejected.is_empty() && self.brackets_dropped.is_empty() && self.bar_rule.is_empty()
    }

    /// Fold another run's counts into this one.
    pub fn absorb(&mut self, other: &Self) {
        for (code, count) in &other.rejected {
            *self.rejected.entry(code).or_default() += count;
        }
        for (code, count) in &other.brackets_dropped {
            *self.brackets_dropped.entry(code).or_default() += count;
        }
        for (code, count) in &other.cancels {
            *self.cancels.entry(code).or_default() += count;
        }
        for (code, count) in &other.bar_rule {
            *self.bar_rule.entry(code).or_default() += count;
        }
        self.late_prints += other.late_prints;
    }

    /// What the bar rule reports once the session's last print is in.
    fn observe_rule(&mut self, diagnostics: BarBuilderDiagnostics) {
        for (code, count) in [
            ("prints_held_uncut", diagnostics.held_prints),
            ("prints_off_grid", diagnostics.off_grid_prints),
        ] {
            if count > 0 {
                *self.bar_rule.entry(code).or_default() += count;
            }
        }
        self.late_prints += diagnostics.late_prints;
    }

    fn observe(&mut self, event: &VenueEvent) {
        match event {
            VenueEvent::Rejected(reason) => {
                *self.rejected.entry(reject_code(reason)).or_default() += 1;
            }
            VenueEvent::BracketDropped { reason } => {
                *self
                    .brackets_dropped
                    .entry(reject_code(reason))
                    .or_default() += 1;
            }
            VenueEvent::Cancelled { reason, .. } => {
                *self.cancels.entry(cancel_code(reason)).or_default() += 1;
            }
            _ => {}
        }
    }
}

/// A stable snake_case token per refusal, for the report and the JSON trail.
///
/// `RejectReason` renders itself as a sentence for a human in the chart's
/// order ticket; a log wants a token that survives a reworded message.
#[must_use]
pub fn reject_code(reason: &RejectReason) -> &'static str {
    match reason {
        RejectReason::NoMarketPrice => "no_market_price",
        RejectReason::QuantityNotPositive => "quantity_not_positive",
        RejectReason::PriceNotPositive => "price_not_positive",
        RejectReason::LimitOnWrongSide(_) => "limit_on_wrong_side",
        RejectReason::StopOnWrongSide(_) => "stop_on_wrong_side",
        RejectReason::CancelAtOnWrongSide(_) => "cancel_at_on_wrong_side",
        RejectReason::StopLossOnWrongSide(_) => "stop_loss_on_wrong_side",
        RejectReason::TakeProfitOnWrongSide(_) => "take_profit_on_wrong_side",
        RejectReason::NoPosition => "no_position",
        RejectReason::UnknownOrder(_) => "unknown_order",
        RejectReason::Venue { .. } => "venue_refused",
        RejectReason::Blocked(_) => "venue_blocked",
    }
}

/// A stable snake_case token per cancellation, same contract as
/// [`reject_code`].
#[must_use]
pub fn cancel_code(reason: &quantick_trading::CancelReason) -> &'static str {
    use quantick_trading::CancelReason;
    match reason {
        CancelReason::User => "user",
        CancelReason::Flatten => "flatten",
        CancelReason::Reset => "reset",
        CancelReason::PriceTouched => "price_touched",
        CancelReason::AccountOccupied => "account_occupied",
        CancelReason::OcoFilled => "oco_filled",
        CancelReason::PositionClosed => "position_closed",
        CancelReason::BracketReplaced => "bracket_replaced",
        CancelReason::Venue => "venue",
    }
}

/// The simulator lent to a strategy for one step, every event a command
/// produces counted on its way back.
struct SimVenue<'a> {
    sim: &'a mut Simulator,
    anomalies: &'a mut Anomalies,
}

impl StrategyPort for SimVenue<'_> {
    fn apply(&mut self, command: quantick_trading::Command) -> Vec<VenueEvent> {
        let events = self.sim.apply(command);
        for event in &events {
            self.anomalies.observe(event);
        }
        events
    }

    /// No position and no resting order — [`Account::is_flat`], exactly
    /// what `ForceRegion` read before the shared runner.
    ///
    /// Not the chart's gate: a print that closes several bars can leave a
    /// market entry queued for the next print, and the chart's paper
    /// account also counts that in-flight order as not flat. The
    /// divergence predates the runner and is preserved here on purpose,
    /// so moving the seam changed no backtest; aligning it is a follow-up.
    fn is_flat(&self) -> bool {
        self.account().is_flat()
    }
}

impl SimPort for SimVenue<'_> {
    fn account(&self) -> Account<'_> {
        Account {
            position: self.sim.position(),
            orders: self.sim.orders(),
            mark_price: self.sim.mark_price(),
            mark_timestamp_ms: self.sim.mark_timestamp_ms(),
            closed_trades: self.sim.closed_trades().len(),
            realized_points: self.sim.realized_points(),
        }
    }
}

/// What one recorded session produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRun {
    /// `WINQ26 2026-08-12`, as the session library labels it.
    pub label: String,
    /// Instrument the recording declares.
    pub symbol: String,
    /// File the prints came from.
    pub path: PathBuf,
    /// Prints read.
    pub prints: usize,
    /// Bars the rule closed over them.
    pub bars: usize,
    /// Metrics over the round trips that completed.
    pub report: PerformanceReport,
    /// The round trips themselves, in the order they closed.
    pub trades: Vec<ClosedTrade>,
    /// What the tape refused.
    pub anomalies: Anomalies,
    /// The position still open when the recording ended — its side and
    /// quantity — or `None` if the session ended flat.
    ///
    /// It is **not** counted in `report`: no print proves an exit, and
    /// flattening at the last mark would invent a fill. The report names it
    /// instead of quietly rounding the day off, and names which way it was
    /// facing, because "a trade was left open" and "a *short* was left open
    /// into a rally" are not the same warning.
    pub open_at_end: Option<(Side, Decimal)>,
    /// Entry orders still resting when the recording ended — the retest
    /// limit's analogue of `open_at_end`: silently dropping it would make
    /// "the order never filled" and "the order was still waiting" read the
    /// same in the report.
    pub resting_at_end: usize,
}

/// Run one strategy over one recorded session.
///
/// The order inside the loop is the contract:
///
/// 1. `sim.on_trade(print)` — resting orders, brackets and queued market
///    actions meet the print **before** anything looks at it. An order placed
///    on the previous bar fills here, which is why a decision can never act
///    on the print that triggered it.
/// 2. `builder.push_into(print)` — every bar the print closed, oldest first:
///    one at most for most rules, one per brick level a Renko print clears.
/// 3. On each close: the host evaluates indicators, then the strategy steps
///    the bar through the simulator it is lent ([`Strategy::on_closed_bar`]),
///    whose `sim.apply` queues its commands for the *next* print.
///    A bar cut late, from prints the builder held before this one — the
///    bricks of the prints a Renko builder held while it read its step —
///    only warms the indicators up: no one could act on it when it closed,
///    so the strategy is not asked, as the chart hands it to no strategy.
///
/// The builder is the chart's rule, built fresh for each session: within a
/// session it cuts what the chart cuts from the same prints, and nothing is
/// read ahead — a Renko step comes off the prints already played. The chart
/// carries its bricks over a session's open instead, so a session's first
/// bricks can differ between the two. What the rule could not cut — a
/// session that never showed it the step, prints off the step it froze — is
/// counted in [`Anomalies::bar_rule`]; prints stamped out of order in
/// [`Anomalies::late_prints`].
///
/// Indicator and simulator state are created here and dropped with the
/// session: nothing carries over into the next recorded day.
///
/// # Panics
///
/// On a deal-count (`trades:N`) spec: a recorded session carries no deal
/// counter to cut it on. [`crate::bars::parse_runnable`] refuses that spec
/// with a typed error before any run, so reaching this is a caller's bug.
pub fn run_session(
    session: &Session,
    spec: impl Into<BarConfiguration>,
    strategy: &mut dyn Strategy,
) -> SessionRun {
    run_session_with_costs(session, spec, strategy, FillCosts::default())
}

/// [`run_session`] on a simulator whose fills pay `costs`: slippage on
/// market-style fills, conservative limits, a commission per side.
///
/// # Panics
///
/// As [`run_session`].
pub fn run_session_with_costs(
    session: &Session,
    spec: impl Into<BarConfiguration>,
    strategy: &mut dyn Strategy,
    costs: FillCosts,
) -> SessionRun {
    let spec = spec.into();
    assert!(
        BarInputAvailability::PRINTS
            .refusal(spec.requirements())
            .is_none(),
        "{} needs the venue's deal counter, which a recorded session does not carry; \
         bars::parse_runnable refuses it before a run",
        spec.to_config_string()
    );
    let mut builder = spec.build();
    let mut host = IndicatorHost::new();
    let slots: Vec<InstanceId> = strategy
        .indicators()
        .into_iter()
        .map(|indicator| host.add(indicator))
        .collect();
    let mut sim = Simulator::with_costs(costs);
    let mut anomalies = Anomalies::default();
    let mut bars = 0usize;
    let mut closed = Vec::new();

    for trade in &session.trades {
        let events = sim.on_trade(trade);
        for event in &events {
            anomalies.observe(event);
        }
        // Self-protection commands (a dropped bracket's close) apply now;
        // applying one emits nothing, so the echo terminates.
        strategy.on_print_events(
            &events,
            &mut SimVenue {
                sim: &mut sim,
                anomalies: &mut anomalies,
            },
        );
        let late = builder.push_into(trade, &mut closed);
        for (cut, bar) in closed.drain(..).enumerate() {
            host.push_closed_bar(&bar);
            let index = bars;
            bars += 1;
            if cut < late {
                // Cut from prints held before this one: warm-up, no order.
                continue;
            }
            strategy.on_closed_bar(
                &bar,
                index,
                Signals::new(&host, &slots),
                &mut SimVenue {
                    sim: &mut sim,
                    anomalies: &mut anomalies,
                },
            );
        }
    }
    strategy.end_of_session();
    anomalies.observe_rule(builder.diagnostics());

    let trades = sim.closed_trades().to_vec();
    SessionRun {
        label: session.label(),
        symbol: session.symbol.clone(),
        path: session.path.clone(),
        prints: session.trades.len(),
        bars,
        report: PerformanceReport::from_trades(&trades),
        trades,
        anomalies,
        open_at_end: sim
            .position()
            .map(|position| (position.side, position.quantity)),
        resting_at_end: sim.orders().len(),
    }
}

/// How the per-session results are spread — the part an average hides.
///
/// A strategy with a good aggregate and one session carrying it is not the
/// same instrument as one that is flat every day, and the aggregate report
/// alone cannot tell them apart.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Distribution {
    /// Sessions run.
    pub sessions: usize,
    /// Sessions that ended net positive.
    pub up: usize,
    /// Sessions that ended net negative.
    pub down: usize,
    /// Sessions that traded and ended exactly flat.
    pub flat: usize,
    /// Sessions that produced no closed trade at all.
    pub without_trades: usize,
    /// Sessions still holding a position when the recording ended.
    pub open_at_end: usize,
    /// Best session by net points, and its label.
    pub best: Option<(String, Decimal)>,
    /// Worst session by net points, and its label.
    pub worst: Option<(String, Decimal)>,
    /// Median net points across the sessions that traded. `None` when none
    /// did — a median of nothing is not zero.
    pub median_net: Option<Decimal>,
}

/// A whole run: every session, the aggregate, and the spread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// The strategy that produced it.
    pub strategy: String,
    /// The bar rule it ran on.
    pub spec: BarConfiguration,
    /// The rule that decided its resting limits filled.
    pub limit_fills: LimitFills,
    /// Per-session results, in the order the sessions were run.
    pub sessions: Vec<SessionRun>,
    /// Metrics over every round trip of every session, concatenated in
    /// session order — so the aggregate drawdown is the equity curve of the
    /// whole period, not the worst single day.
    pub aggregate: PerformanceReport,
    /// How the sessions are spread.
    pub distribution: Distribution,
    /// Every session's refusals, summed.
    pub anomalies: Anomalies,
}

impl RunOutcome {
    /// Fold finished sessions into a run. Sessions keep the order they were
    /// run in, which the library scan already fixed as (symbol, date, path).
    #[must_use]
    pub fn from_sessions(
        strategy: &str,
        spec: impl Into<BarConfiguration>,
        limit_fills: LimitFills,
        sessions: Vec<SessionRun>,
    ) -> Self {
        let spec = spec.into();
        let mut all_trades = Vec::new();
        let mut anomalies = Anomalies::default();
        let mut distribution = Distribution {
            sessions: sessions.len(),
            ..Distribution::default()
        };
        let mut nets: Vec<Decimal> = Vec::new();

        for session in &sessions {
            all_trades.extend(session.trades.iter().cloned());
            anomalies.absorb(&session.anomalies);
            if session.open_at_end.is_some() {
                distribution.open_at_end += 1;
            }
            if session.trades.is_empty() {
                distribution.without_trades += 1;
                continue;
            }
            let net = session.report.net_points;
            nets.push(net);
            match net.cmp(&Decimal::ZERO) {
                std::cmp::Ordering::Greater => distribution.up += 1,
                std::cmp::Ordering::Less => distribution.down += 1,
                std::cmp::Ordering::Equal => distribution.flat += 1,
            }
            let better = distribution
                .best
                .as_ref()
                .is_none_or(|(_, best)| net > *best);
            if better {
                distribution.best = Some((session.label.clone(), net));
            }
            let worse = distribution
                .worst
                .as_ref()
                .is_none_or(|(_, worst)| net < *worst);
            if worse {
                distribution.worst = Some((session.label.clone(), net));
            }
        }
        distribution.median_net = median(&mut nets);

        Self {
            strategy: strategy.to_owned(),
            spec,
            limit_fills,
            aggregate: PerformanceReport::from_trades(&all_trades),
            sessions,
            distribution,
            anomalies,
        }
    }
}

/// The median of the sessions that traded; the mean of the middle two when
/// the count is even (halving a decimal is exact, so this stays reproducible).
fn median(values: &mut [Decimal]) -> Option<Decimal> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[middle])
    } else {
        values[middle - 1]
            .checked_add(values[middle])
            .and_then(|sum| sum.checked_div(Decimal::TWO))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_of_nothing_is_not_zero() {
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [Decimal::from(3)]), Some(Decimal::from(3)));
        assert_eq!(
            median(&mut [Decimal::from(1), Decimal::from(4)]),
            Some(Decimal::from_str_exact("2.5").expect("a decimal"))
        );
        assert_eq!(
            median(&mut [Decimal::from(9), Decimal::from(1), Decimal::from(4)]),
            Some(Decimal::from(4)),
            "the input is sorted before the middle is taken"
        );
    }

    #[test]
    fn anomaly_counts_add_up_across_sessions() {
        let mut a = Anomalies::default();
        a.observe(&VenueEvent::Rejected(RejectReason::NoMarketPrice));
        a.observe(&VenueEvent::Rejected(RejectReason::NoMarketPrice));
        a.observe(&VenueEvent::BracketDropped {
            reason: RejectReason::StopLossOnWrongSide(quantick_engine::Side::Buy),
        });
        assert_eq!(a.rejections(), 2);
        assert_eq!(a.dropped_brackets(), 1);
        assert!(!a.is_clean());

        let mut total = Anomalies::default();
        total.absorb(&a);
        total.absorb(&a);
        assert_eq!(total.rejections(), 4);
        assert_eq!(total.rejected.get("no_market_price"), Some(&4));
        assert_eq!(total.dropped_brackets(), 2);
        assert!(Anomalies::default().is_clean());
    }

    #[test]
    fn prints_the_bar_rule_could_not_cut_dirty_the_run_and_add_up() {
        let mut a = Anomalies::default();
        a.observe_rule(quantick_engine::BarBuilderDiagnostics {
            held_prints: 7,
            late_prints: 2,
            ..Default::default()
        });
        a.observe_rule(quantick_engine::BarBuilderDiagnostics::default());
        assert_eq!(a.bar_rule.get("prints_held_uncut"), Some(&7));
        assert_eq!(a.bar_rule.get("prints_off_grid"), None, "zero is no entry");
        assert_eq!(a.late_prints, 2, "labelled beside the codes, never summed");
        assert!(!a.is_clean());

        let mut total = Anomalies::default();
        total.absorb(&a);
        total.absorb(&a);
        assert_eq!(total.bar_rule_prints(), 14);
        assert_eq!(total.late_prints, 4);

        let mut late_only = Anomalies::default();
        late_only.observe_rule(quantick_engine::BarBuilderDiagnostics {
            late_prints: 1,
            ..Default::default()
        });
        assert!(late_only.is_clean(), "a late print is placed, not refused");
    }
}
