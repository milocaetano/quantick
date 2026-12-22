//! Closes grouped back into the positions they came out of: the one rule for
//! what counts as one trade, which every report and list reads.
//!
//! [`Book`](crate::Book) books one [`ClosedTrade`] per exit. Closes of one
//! journal that share `opened_ms` and side are one position: scale-ins keep
//! `opened_ms`, a reversal opens the other side. Which journal (session file
//! and symbol) a close belongs to is the caller's to say.

use std::collections::BTreeMap;

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::ClosedTrade;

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
}

impl Positions {
    /// Group `exits`, given in closing order, each with the identity of the
    /// journal it was booked in.
    #[must_use]
    pub fn group<'a, J: Ord>(exits: impl IntoIterator<Item = (J, &'a ClosedTrade)>) -> Self {
        let mut seen: BTreeMap<(J, i64, bool), usize> = BTreeMap::new();
        let mut groups: Vec<Vec<(usize, &ClosedTrade)>> = Vec::new();
        let mut count = 0;
        for (index, (journal, trade)) in exits.into_iter().enumerate() {
            let key = key(journal, trade);
            let at = *seen.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[at].push((index, trade));
            count = index + 1;
        }
        groups.sort_by_key(|group| group.last().map(|(index, _)| *index));
        let mut of_exit = vec![0; count];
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
        Self { all, of_exit }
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
