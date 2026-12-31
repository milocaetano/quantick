//! Named exit strategies: the ladder a trader keeps, not the one they retype.
//!
//! A strategy is a short list of rows (a share of the quantity, a gain and a loss
//! in ticks) that resolves into a [`Bracket`] once an entry names its side, price
//! and size. The chart's projection and the ticket's placement both call this one
//! resolution, so they cannot disagree. Ticks only: money enters via `crate::risk_sizing`.

use quantick_engine::Side;
use quantick_engine::display::display_decimal;
use quantick_trading::{Bracket, ExitPart, LadderError, MAX_EXIT_PARTS};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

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
    /// The shares do not add up to a whole position; what they add up to.
    SharesDoNotSumToWhole(Decimal),
    /// A row has neither a gain nor a loss.
    RowProtectsNothing,
    /// A share is zero or negative.
    ShareNotPositive,
    /// The resolved ladder was refused by the simulator.
    Ladder(LadderError),
}

impl StrategyError {
    /// What is wrong, as the plan's card heads it.
    #[must_use]
    pub fn problem(self) -> String {
        match self {
            Self::Empty => "The plan has no exit".to_owned(),
            Self::TooManyRows => "The plan has more than four exits".to_owned(),
            Self::SharesDoNotSumToWhole(total) => {
                format!(
                    "The exits close {}% of the position",
                    display_decimal(total)
                )
            }
            Self::RowProtectsNothing => "An exit has no stop and no target".to_owned(),
            Self::ShareNotPositive => "An exit closes 0%".to_owned(),
            Self::Ladder(error) => format!("The exits cannot be placed: {}", error.advice()),
        }
    }

    /// How to fix it.
    #[must_use]
    pub fn fix(self) -> String {
        match self {
            Self::Empty => "Add an exit to use this plan.".to_owned(),
            Self::TooManyRows => "Merge two of them to use this plan.".to_owned(),
            Self::SharesDoNotSumToWhole(total) => {
                let (word, gap) = if total < Decimal::ONE_HUNDRED {
                    ("Add", Decimal::ONE_HUNDRED - total)
                } else {
                    ("Remove", total - Decimal::ONE_HUNDRED)
                };
                let more = if word == "Add" { " more" } else { "" };
                format!("{word} {}%{more} to use this plan.", display_decimal(gap))
            }
            Self::RowProtectsNothing => "Type one of them, or remove the exit.".to_owned(),
            Self::ShareNotPositive => "Give it a share, or remove it.".to_owned(),
            Self::Ladder(_) => "Change its distances, or pick another plan.".to_owned(),
        }
    }

    /// Both, as one sentence for a refusal.
    #[must_use]
    pub fn advice(self) -> String {
        format!("{}. {}", self.problem(), self.fix())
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
            return Err(StrategyError::SharesDoNotSumToWhole(total));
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
            name: format!("Plan {}", existing + 1),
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
    /// With the shares at 100% the last row gives half of its share to the new
    /// one; with no row to halve (a strategy with no shares) the new row takes
    /// the whole of it.
    pub fn push_row(&mut self) {
        let assigned: Decimal = self.rows.iter().map(|row| row.share_percent).sum();
        let share = match self.rows.last_mut() {
            Some(last) if assigned >= Decimal::ONE_HUNDRED => {
                let half = (last.share_percent / Decimal::TWO).round_dp(2);
                last.share_percent -= half;
                half
            }
            _ => Decimal::ONE_HUNDRED - assigned,
        };
        self.rows.push(StrategyRow {
            share_percent: share,
            gain_ticks: Some(NEW_RUNG_TICKS),
            loss_ticks: Some(NEW_RUNG_TICKS),
        });
    }

    /// The plan as the selector's list hints it: `stop / target` in points
    /// for one exit, else how many there are.
    #[must_use]
    pub fn hint(&self, tick: Option<Decimal>) -> String {
        match (self.rows.as_slice(), tick) {
            ([row], Some(tick)) => {
                let points = |ticks: Option<u32>| {
                    ticks.map_or_else(|| "-".to_owned(), |t| points_text(t, tick))
                };
                format!("{} / {}", points(row.loss_ticks), points(row.gain_ticks))
            }
            ([_], None) => String::new(),
            (rows, _) => format!("{} exits", rows.len()),
        }
    }
}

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

impl StrategyEdit {
    /// The edit a row's typed stop and target make; `None` when neither was
    /// typed. An empty box clears its leg.
    pub fn levels_typed(
        row: usize,
        rung: &StrategyRow,
        stop: Option<String>,
        target: Option<String>,
        tick: Decimal,
    ) -> Option<Self> {
        let typed = |text: Option<String>| text.and_then(|text| ticks_typed(&text, tick));
        let (loss, gain) = (typed(stop), typed(target));
        (loss.is_some() || gain.is_some()).then(|| Self::SetTicks {
            row,
            gain: gain.unwrap_or(rung.gain_ticks),
            loss: loss.unwrap_or(rung.loss_ticks),
        })
    }

    /// A share as typed: empty is none of the position; `None` for what is no number.
    #[must_use]
    pub fn share_typed(row: usize, text: &str) -> Option<Self> {
        let typed = text.trim();
        let percent = if typed.is_empty() {
            Decimal::ZERO
        } else {
            typed.parse().ok()?
        };
        Some(Self::SetShare { row, percent })
    }
}

/// "1 contract", "2 contracts".
#[must_use]
pub fn contracts(quantity: Decimal) -> String {
    let word = if quantity == Decimal::ONE {
        "contract"
    } else {
        "contracts"
    };
    format!("{} {word}", quantity.normalize())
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

/// `ticks` of the instrument as points, written out.
#[must_use]
pub fn points_text(ticks: u32, tick: Decimal) -> String {
    // Exact, never rounded for show: the box reads it back.
    tick.saturating_mul(Decimal::from(ticks))
        .normalize()
        .to_string()
}

/// The whole ticks nearest `points`, never less than one.
#[must_use]
pub fn ticks_of(points: Decimal, tick: Decimal) -> u32 {
    let ticks = points.checked_div(tick).map_or(Decimal::ONE, |steps| {
        steps.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
    });
    u32::try_from(ticks).map_or(MAX_RUNG_TICKS, |t| t.clamp(1, MAX_RUNG_TICKS))
}

/// A points box as typed: empty is no leg, a positive number its ticks, and
/// anything else (a half-typed value) nothing to change.
#[must_use]
pub fn ticks_typed(text: &str, tick: Decimal) -> Option<Option<u32>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    let points: Decimal = text.parse().ok()?;
    (points > Decimal::ZERO).then(|| Some(ticks_of(points, tick)))
}

/// One exit of a resolved order: what it closes, and how far its stop and
/// target sit from the entry, in points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitLeg {
    pub quantity: Decimal,
    pub stop: Option<Decimal>,
    pub target: Option<Decimal>,
}

impl ExitLeg {
    /// Who this exit closes, among `legs` exits.
    #[must_use]
    pub fn who(&self, legs: usize) -> String {
        match legs {
            1 => "All".to_owned(),
            _ => contracts(self.quantity),
        }
    }
}

/// The exits `bracket` rests around `entry`, for an order of `quantity`.
#[must_use]
pub fn exit_legs(bracket: &Bracket, entry: Decimal, quantity: Decimal) -> Vec<ExitLeg> {
    let away = |level: Decimal| (level - entry).abs().normalize();
    bracket
        .parts()
        .map(|part| ExitLeg {
            quantity: part.quantity.unwrap_or(quantity),
            stop: part.stop_loss.map(away),
            target: part.take_profit.map(away),
        })
        .collect()
}

/// What `legs` do, a line each: the words, and the figure they lead to.
#[must_use]
pub fn outcome_lines(legs: &[ExitLeg]) -> Vec<(String, String)> {
    let count = |leg: &ExitLeg| display_decimal(leg.quantity);
    let mut lines: Vec<(String, String)> = legs
        .iter()
        .map(|leg| match leg.target {
            Some(target) => (
                format!("{} leaves at", count(leg)),
                format!("+{target} pts"),
            ),
            None => (
                format!("{} stays with no target", count(leg)),
                String::new(),
            ),
        })
        .collect();
    let shared = legs
        .first()
        .filter(|first| legs.iter().all(|leg| leg.stop == first.stop));
    match shared.and_then(|first| first.stop) {
        Some(stop) => {
            let who = match legs.len() {
                1 => "Stops at".to_owned(),
                2 => "Both stop at".to_owned(),
                _ => "All stop at".to_owned(),
            };
            lines.push((who, format!("-{stop} pts")));
        }
        None => lines.extend(legs.iter().map(|leg| match leg.stop {
            Some(stop) => (format!("{} stops at", count(leg)), format!("-{stop} pts")),
            None => (format!("{} has no stop", count(leg)), String::new()),
        })),
    }
    lines
}

#[cfg(test)]
#[path = "order_strategies_tests.rs"]
mod order_strategies_tests;
