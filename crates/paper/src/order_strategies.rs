//! Named exit strategies: the ladder a trader keeps, not the one they retype.
//!
//! A strategy is a short list of rows (a share of the quantity, a gain and a loss
//! in ticks) that resolves into a [`Bracket`] once an entry names its side, price
//! and size. The chart's projection and the ticket's placement both call this one
//! resolution, so they cannot disagree. Ticks only: money enters via `crate::risk_sizing`.

use quantick_engine::Side;
use quantick_trading::{Bracket, ExitPart, LadderError, MAX_EXIT_PARTS};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::format::fmt_decimal;

/// The most rows one strategy may carry: the simulator's own ladder bound, so the
/// editor can refuse an extra row while it is typed.
pub const MAX_ROWS: usize = MAX_EXIT_PARTS;

/// The distance a freshly added rung starts at, in ticks.
pub const NEW_RUNG_TICKS: u32 = 20;

/// One rung of a named strategy, in the units its editor shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyRow {
    /// Share of the entry's quantity this rung closes, in percent.
    pub share_percent: Decimal,
    /// Distance to the target, in ticks; `None` leaves the rung with no
    /// target, which is how a runner is expressed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_ticks: Option<u32>,
    /// Distance to the stop, in ticks; `None` leaves the rung unstopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_ticks: Option<u32>,
}

impl StrategyRow {
    fn is_bare(&self) -> bool {
        self.gain_ticks.is_none() && self.loss_ticks.is_none()
    }
}

/// A named exit ladder the trader keeps between sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderStrategy {
    pub name: String,
    pub rows: Vec<StrategyRow>,
}

/// Why a strategy cannot be used as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyError {
    /// No rows at all.
    Empty,
    /// More rows than [`MAX_ROWS`].
    TooManyRows,
    /// The shares do not add up to a whole position.
    SharesDoNotSumToWhole,
    /// A row has neither a gain nor a loss.
    RowProtectsNothing,
    /// A share is zero or negative.
    ShareNotPositive,
    /// The resolved ladder was refused by the simulator.
    Ladder(LadderError),
}

impl StrategyError {
    /// A sentence for the trader, saying what to do instead.
    pub fn advice(self) -> &'static str {
        match self {
            Self::Empty => "a strategy needs at least one row",
            Self::TooManyRows => "a strategy takes at most four rows - merge two of them",
            Self::SharesDoNotSumToWhole => "the shares must add up to 100%",
            Self::RowProtectsNothing => "every row needs a gain or a loss - give this one either",
            Self::ShareNotPositive => "every row must close a positive share",
            Self::Ladder(error) => error.advice(),
        }
    }
}

impl OrderStrategy {
    /// Check the strategy as written, without needing an order.
    ///
    /// # Errors
    ///
    /// The first [`StrategyError`] the rows commit, in reading order.
    pub fn validate(&self) -> Result<(), StrategyError> {
        if self.rows.is_empty() {
            return Err(StrategyError::Empty);
        }
        if self.rows.len() > MAX_ROWS {
            return Err(StrategyError::TooManyRows);
        }
        let mut total = Decimal::ZERO;
        for row in &self.rows {
            if row.share_percent <= Decimal::ZERO {
                return Err(StrategyError::ShareNotPositive);
            }
            if row.is_bare() {
                return Err(StrategyError::RowProtectsNothing);
            }
            total = total.saturating_add(row.share_percent);
        }
        if total != Decimal::ONE_HUNDRED {
            return Err(StrategyError::SharesDoNotSumToWhole);
        }
        Ok(())
    }

    /// The ladder this strategy makes of one entry.
    ///
    /// Shares become quantities against `quantity`, and the last row takes
    /// whatever rounding left over — a ladder that protected 1.99 of two
    /// contracts would leave a sliver of the position naked, which is the
    /// one outcome a protective ladder may never produce.
    ///
    /// # Errors
    ///
    /// [`StrategyError`] when the strategy is invalid, or when the ladder it
    /// resolves to is one the simulator refuses.
    pub fn resolve(
        &self,
        side: Side,
        entry: Decimal,
        quantity: Decimal,
        tick: Decimal,
    ) -> Result<Bracket, StrategyError> {
        self.validate()?;
        let mut parts: Vec<ExitPart> = Vec::with_capacity(self.rows.len());
        let mut assigned = Decimal::ZERO;
        for (index, row) in self.rows.iter().enumerate() {
            let last = index + 1 == self.rows.len();
            let share = if last {
                quantity.saturating_sub(assigned)
            } else {
                let raw = quantity.saturating_mul(row.share_percent) / Decimal::ONE_HUNDRED;
                // Round to the quantity's own precision so a third of three
                // contracts is one contract, not 0.999999.
                raw.round_dp(quantity.scale())
            };
            assigned = assigned.saturating_add(share);
            if share <= Decimal::ZERO {
                // The instrument is too small to split this finely. Skipping
                // the rung is honest: the remaining rows still cover the
                // whole quantity, because the last one takes the remainder.
                continue;
            }
            parts.push(ExitPart {
                quantity: Some(share),
                stop_loss: row
                    .loss_ticks
                    .map(|ticks| offset(side, entry, tick, ticks, true)),
                take_profit: row
                    .gain_ticks
                    .map(|ticks| offset(side, entry, tick, ticks, false)),
            });
        }
        Bracket::ladder(&parts).map_err(StrategyError::Ladder)
    }
}

/// A level `ticks` away from `entry`, on the losing side for a stop and the
/// winning side for a target.
fn offset(side: Side, entry: Decimal, tick: Decimal, ticks: u32, losing: bool) -> Decimal {
    let distance = tick.saturating_mul(Decimal::from(ticks));
    let away = match (side, losing) {
        (Side::Buy, true) | (Side::Sell, false) => false,
        (Side::Buy, false) | (Side::Sell, true) => true,
    };
    if away {
        entry.saturating_add(distance)
    } else {
        entry.saturating_sub(distance)
    }
}

/// The editor's structural edits: what a new strategy, a new row and the
/// one-line summary are, decided here so the window only draws them.
impl OrderStrategy {
    /// A ladder to start from: one rung covering the whole position, which
    /// is the plain bracket a trader already knows, ready to be split.
    /// `existing` is how many strategies the list holds already, which
    /// names this one.
    #[must_use]
    pub fn starter(existing: usize) -> Self {
        Self {
            name: format!("Strategy {}", existing + 1),
            rows: vec![StrategyRow {
                share_percent: Decimal::ONE_HUNDRED,
                gain_ticks: Some(NEW_RUNG_TICKS),
                loss_ticks: Some(NEW_RUNG_TICKS),
            }],
        }
    }

    /// Split the exit one more time.
    ///
    /// The new row takes what is left of 100%, and when nothing is left it halves the
    /// last row, so a strategy never turns invalid the instant a row appears.
    ///
    /// # Panics
    ///
    /// When the shares already reach 100% and there is no row to halve,
    /// which a strategy with shares has not got.
    pub fn push_row(&mut self) {
        let assigned: Decimal = self.rows.iter().map(|row| row.share_percent).sum();
        let share = if assigned < Decimal::ONE_HUNDRED {
            Decimal::ONE_HUNDRED - assigned
        } else {
            #[allow(
                clippy::expect_used,
                reason = "shares of 100% or more imply a row exists; a strategy with shares has one"
            )]
            let last = self
                .rows
                .last_mut()
                .expect("a strategy always has a row to split");
            let half = (last.share_percent / Decimal::TWO).round_dp(2);
            last.share_percent -= half;
            half
        };
        self.rows.push(StrategyRow {
            share_percent: share,
            gain_ticks: Some(NEW_RUNG_TICKS),
            loss_ticks: Some(NEW_RUNG_TICKS),
        });
    }

    /// The strategy said in one line: the rungs, in the trader's own order.
    #[must_use]
    pub fn summary(&self) -> String {
        let rungs: Vec<String> = self
            .rows
            .iter()
            .map(|row| {
                let gain = row
                    .gain_ticks
                    .map_or_else(|| "runs".to_owned(), |ticks| format!("+{ticks}"));
                let loss = row
                    .loss_ticks
                    .map_or_else(|| "no stop".to_owned(), |ticks| format!("-{ticks}"));
                format!("{}% {gain}/{loss}", fmt_decimal(row.share_percent))
            })
            .collect();
        rungs.join(" · ")
    }
}

/// The farthest a rung may sit from its entry, in ticks.
pub const MAX_RUNG_TICKS: u32 = 100_000;

/// One change to a strategy's name or rows: the editor sends these, and
/// [`OrderStrategy::apply`] decides each, so any other caller edits a ladder
/// through the same refusals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyEdit {
    Rename(String),
    /// A row's share of the quantity, in percent; kept to two decimals.
    SetShare {
        row: usize,
        percent: Decimal,
    },
    /// A row's target and stop distances; `None` removes that leg.
    SetTicks {
        row: usize,
        gain: Option<u32>,
        loss: Option<u32>,
    },
    /// Split the exit once more, as [`OrderStrategy::push_row`] does.
    AddRow,
    RemoveRow(usize),
}

/// Why a [`StrategyEdit`] was refused; the strategy is left unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyEditError {
    /// The edit names a row the strategy does not have.
    NoSuchRow,
    /// The strategy already holds [`MAX_ROWS`] rows.
    RowLimit,
    /// A share outside 0–100%.
    ShareOutOfRange,
    /// A distance outside 1–[`MAX_RUNG_TICKS`] ticks.
    TicksOutOfRange,
}

impl OrderStrategy {
    /// Apply one edit. An edit may leave the strategy invalid, as a half-typed
    /// ladder is: [`OrderStrategy::validate`] says so; this refuses only what
    /// no ladder could hold.
    ///
    /// # Errors
    ///
    /// [`StrategyEditError`] naming the refused value; nothing changes.
    pub fn apply(&mut self, edit: StrategyEdit) -> Result<(), StrategyEditError> {
        match edit {
            StrategyEdit::Rename(name) => self.name = name,
            StrategyEdit::SetShare { row, percent } => {
                if !(Decimal::ZERO..=Decimal::ONE_HUNDRED).contains(&percent) {
                    return Err(StrategyEditError::ShareOutOfRange);
                }
                self.row_mut(row)?.share_percent = percent.round_dp(2);
            }
            StrategyEdit::SetTicks { row, gain, loss } => {
                let valid =
                    |ticks: Option<u32>| ticks.is_none_or(|t| (1..=MAX_RUNG_TICKS).contains(&t));
                if !valid(gain) || !valid(loss) {
                    return Err(StrategyEditError::TicksOutOfRange);
                }
                let row = self.row_mut(row)?;
                row.gain_ticks = gain;
                row.loss_ticks = loss;
            }
            StrategyEdit::AddRow => {
                if self.rows.len() >= MAX_ROWS {
                    return Err(StrategyEditError::RowLimit);
                }
                self.push_row();
            }
            StrategyEdit::RemoveRow(row) => {
                if row >= self.rows.len() {
                    return Err(StrategyEditError::NoSuchRow);
                }
                self.rows.remove(row);
            }
        }
        Ok(())
    }

    fn row_mut(&mut self, row: usize) -> Result<&mut StrategyRow, StrategyEditError> {
        self.rows.get_mut(row).ok_or(StrategyEditError::NoSuchRow)
    }
}

#[cfg(test)]
#[path = "order_strategies_tests.rs"]
mod order_strategies_tests;
