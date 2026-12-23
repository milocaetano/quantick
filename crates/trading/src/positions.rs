//! Closes grouped back into the positions they came out of: the one rule for
//! what counts as one trade, which every report and list reads.
//!
//! [`Book`](crate::Book) books one [`ClosedTrade`] per exit. Closes of one
//! journal that share `opened_ms` and side are one position: scale-ins keep
//! `opened_ms`, a reversal opens the other side. Which journal (session file
//! and symbol) a close belongs to is the caller's to say.
//!
//! The summary of closed trades is here too. A trade is read after its fees
//! ([`ClosedTrade::net_points`]): more than zero is a win, less is a loss,
//! zero is a scratch, which counts in the win rate's denominator and ends a
//! run. A trade belongs to the civil day of its last exit.

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_engine::civil::{CivilDate, TzOffset};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::{ClosedTrade, deepest_drawdown};

/// Results added one trade at a time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub count: u64,
    pub wins: u64,
    pub losses: u64,
    /// Every result summed, signed.
    pub net: Decimal,
    /// The wins summed (≥ 0).
    pub gross_profit: Decimal,
    /// The losses summed, as a magnitude (≥ 0).
    pub gross_loss: Decimal,
    /// The best win; zero without one.
    pub largest_win: Decimal,
    /// The worst loss, as a magnitude; zero without one.
    pub largest_loss: Decimal,
}

impl Tally {
    /// Count one trade that resulted in `points` after fees.
    pub fn add(&mut self, points: Decimal) {
        self.count += 1;
        self.net = self.net.saturating_add(points);
        if points > Decimal::ZERO {
            self.wins += 1;
            self.gross_profit = self.gross_profit.saturating_add(points);
            self.largest_win = self.largest_win.max(points);
        } else if points < Decimal::ZERO {
            self.losses += 1;
            self.gross_loss = self.gross_loss.saturating_add(-points);
            self.largest_loss = self.largest_loss.max(-points);
        }
    }

    /// Trades that closed at exactly zero.
    #[must_use]
    pub fn scratches(&self) -> u64 {
        self.count - self.wins - self.losses
    }

    /// `wins / count × 100`, unrounded; `None` without a trade.
    #[must_use]
    pub fn win_rate_pct(&self) -> Option<Decimal> {
        percent(self.wins, self.count)
    }
}

/// `part / whole × 100`; `None` when `whole` is zero.
fn percent(part: u64, whole: u64) -> Option<Decimal> {
    Decimal::from(part)
        .saturating_mul(Decimal::ONE_HUNDRED)
        .checked_div(Decimal::from(whole))
}

/// One position's closes read as one trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedPosition {
    /// The whole position: closed quantity, quantity-weighted entry and exit
    /// prices, summed points, fees and excursions (`None` where any exit
    /// lacks one). Time, exit reason and print id are the last exit's.
    pub total: ClosedTrade,
    /// The input indices of its exits, in closing order.
    pub exits: Vec<usize>,
}

/// The positions a list of closes holds, ordered by their last exit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Positions {
    all: Vec<ClosedPosition>,
    /// Per input close, the position holding it.
    of_exit: Vec<usize>,
    /// Per input close, its result after fees.
    exit_points: Vec<Decimal>,
}

impl Positions {
    /// Group `exits`, given in closing order, each with the identity of the
    /// journal it was booked in.
    #[must_use]
    pub fn group<'a, J: Ord>(exits: impl IntoIterator<Item = (J, &'a ClosedTrade)>) -> Self {
        let mut seen: BTreeMap<(J, i64, bool), usize> = BTreeMap::new();
        let mut groups: Vec<Vec<(usize, &ClosedTrade)>> = Vec::new();
        let mut exit_points = Vec::new();
        for (index, (journal, trade)) in exits.into_iter().enumerate() {
            let key = key(journal, trade);
            let at = *seen.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[at].push((index, trade));
            exit_points.push(trade.net_points());
        }
        groups.sort_by_key(|group| group.last().map(|(index, _)| *index));
        let mut of_exit = vec![0; exit_points.len()];
        let all = groups
            .into_iter()
            .enumerate()
            .filter_map(|(at, group)| {
                for (index, _) in &group {
                    of_exit[*index] = at;
                }
                Some(ClosedPosition {
                    total: total(&group)?,
                    exits: group.iter().map(|(index, _)| *index).collect(),
                })
            })
            .collect();
        Self {
            all,
            of_exit,
            exit_points,
        }
    }

    /// [`Self::len`] over one book's closes, without allocating: a book holds
    /// one position at a time, so a position's exits are consecutive.
    #[must_use]
    pub fn count_in_book<'a, J: PartialEq>(
        exits: impl IntoIterator<Item = (J, &'a ClosedTrade)>,
    ) -> usize {
        let mut last = None;
        let mut count = 0;
        for (journal, trade) in exits {
            let next = Some(key(journal, trade));
            count += usize::from(next != last);
            last = next;
        }
        count
    }

    /// Every position, oldest last exit first.
    #[must_use]
    pub fn all(&self) -> &[ClosedPosition] {
        &self.all
    }

    /// The position holding input close `index`.
    ///
    /// # Panics
    ///
    /// When `index` is past the closes that were grouped.
    #[must_use]
    pub fn holding(&self, index: usize) -> &ClosedPosition {
        &self.all[self.of_exit[index]]
    }

    /// The ordinal of the position holding input close `index`.
    #[must_use]
    pub fn ordinal(&self, index: usize) -> usize {
        self.of_exit[index]
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.all.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Every position counted: wins, losses, net and the largest of each.
    #[must_use]
    pub fn tally(&self) -> Tally {
        tally_of(self.all.iter())
    }

    /// [`Self::tally`] per civil day in `tz`, keyed by day number.
    #[must_use]
    pub fn by_day(&self, tz: TzOffset) -> BTreeMap<i64, Tally> {
        let mut days: BTreeMap<i64, Tally> = BTreeMap::new();
        for position in &self.all {
            let day = day_of(position, tz).day_number();
            days.entry(day)
                .or_default()
                .add(position.total.net_points());
        }
        days
    }

    /// The trades of `date` in `tz`: today's, told which day today is.
    #[must_use]
    pub fn closed_on(&self, date: CivilDate, tz: TzOffset) -> Tally {
        tally_of(
            self.all
                .iter()
                .filter(|position| day_of(position, tz) == date),
        )
    }

    /// The whole-percent win rate as every readout shows it, a midpoint
    /// going to the even number; `None` without a trade.
    #[must_use]
    pub fn whole_win_rate(wins: u64, trades: u64) -> Option<u64> {
        percent(wins, trades)?.round_dp(0).to_u64()
    }

    /// The losing run after a trade that resulted in `result` followed a run
    /// of `before`: a loss extends it, anything else ends it. The caller says
    /// which result it reads.
    #[must_use]
    pub fn losing_run_after(before: u32, result: Decimal) -> u32 {
        if result < Decimal::ZERO {
            before.saturating_add(1)
        } else {
            0
        }
    }

    /// How many positions lost in a row up to the latest one.
    #[must_use]
    pub fn losses_in_a_row(&self) -> u32 {
        self.all.iter().fold(0, |run, position| {
            Self::losing_run_after(run, position.total.net_points())
        })
    }

    /// The longest runs of wins and of losses, as `(wins, losses)`.
    #[must_use]
    pub fn longest_runs(&self) -> (u64, u64) {
        let (mut wins, mut losses) = (0u64, 0u32);
        let (mut most_wins, mut most_losses) = (0u64, 0u32);
        for position in &self.all {
            let points = position.total.net_points();
            wins = if points > Decimal::ZERO { wins + 1 } else { 0 };
            losses = Self::losing_run_after(losses, points);
            most_wins = most_wins.max(wins);
            most_losses = most_losses.max(losses);
        }
        (most_wins, u64::from(most_losses))
    }

    /// The realized equity `E_0..E_n` (`E_0 = 0`), one point per exit in the
    /// order given: a partial exit moves it when it closes.
    #[must_use]
    pub fn equity_curve(&self) -> Vec<Decimal> {
        let mut equity = Decimal::ZERO;
        let mut curve = vec![equity];
        for points in &self.exit_points {
            equity = equity.saturating_add(*points);
            curve.push(equity);
        }
        curve
    }

    /// [`deepest_drawdown`] of [`Self::equity_curve`].
    #[must_use]
    pub fn drawdown(&self) -> Option<(usize, usize, Decimal)> {
        deepest_drawdown(&self.equity_curve())
    }
}

fn tally_of<'a>(positions: impl Iterator<Item = &'a ClosedPosition>) -> Tally {
    let mut tally = Tally::default();
    for position in positions {
        tally.add(position.total.net_points());
    }
    tally
}

/// The civil day `position` belongs to: its last exit's.
fn day_of(position: &ClosedPosition, tz: TzOffset) -> CivilDate {
    CivilDate::from_ms(position.total.closed_ms, tz)
}

/// What two closes share when they belong to one position.
fn key<J>(journal: J, trade: &ClosedTrade) -> (J, i64, bool) {
    (journal, trade.opened_ms, trade.side == Side::Buy)
}

/// The exits of one position, in closing order, summed into one trade.
fn total(group: &[(usize, &ClosedTrade)]) -> Option<ClosedTrade> {
    let ((_, last), earlier) = group.split_last()?;
    let mut total = (*last).clone();
    if earlier.is_empty() {
        return Some(total);
    }
    for (_, exit) in earlier {
        total.quantity = total.quantity.saturating_add(exit.quantity);
        total.pnl_points = total.pnl_points.saturating_add(exit.pnl_points);
        total.fees_points = total.fees_points.saturating_add(exit.fees_points);
        total.mae_points = sum_known(total.mae_points, exit.mae_points);
        total.mfe_points = sum_known(total.mfe_points, exit.mfe_points);
    }
    total.entry_price = weighted(group, total.quantity, |trade| trade.entry_price);
    total.exit_price = weighted(group, total.quantity, |trade| trade.exit_price);
    Some(total)
}

fn sum_known(a: Option<Decimal>, b: Option<Decimal>) -> Option<Decimal> {
    Some(a?.saturating_add(b?))
}

/// The quantity-weighted price across `group`; the last exit's where the
/// quantity is zero.
fn weighted(
    group: &[(usize, &ClosedTrade)],
    quantity: Decimal,
    price: fn(&ClosedTrade) -> Decimal,
) -> Decimal {
    let value = group.iter().fold(Decimal::ZERO, |sum, (_, trade)| {
        sum.saturating_add(price(trade).saturating_mul(trade.quantity))
    });
    value.checked_div(quantity).unwrap_or_else(|| {
        group
            .last()
            .map_or(Decimal::ZERO, |(_, trade)| price(trade))
    })
}

#[cfg(test)]
#[path = "positions_tests.rs"]
mod tests;
