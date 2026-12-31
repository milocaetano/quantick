//! Named exit strategies: the ladder a trader keeps, not the one they retype.
//!
//! A strategy is a short list of rows (a share of the quantity, a gain and a loss
//! in points, or in ticks for a plan saved before) that resolves into a [`Bracket`] once an entry names its side, price
//! and size. The chart's projection and the ticket's placement both call this one
//! resolution, so they cannot disagree. Distances only: money enters via `crate::risk_sizing`.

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
    /// Distance to the target as typed in points: the same on every route,
    /// whatever its tick. A leg holds points or ticks, never both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_points: Option<Decimal>,
    /// The stop's distance in points; see [`Self::gain_points`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_points: Option<Decimal>,
}

impl StrategyRow {
    fn is_bare(&self) -> bool {
        let gain = self.gain_ticks.is_none() && self.gain_points.is_none();
        gain && self.loss_ticks.is_none() && self.loss_points.is_none()
    }

    /// The stop's distance in points, written out; `None` for no stop, and
    /// for a tick leg while the tick is unknown.
    #[must_use]
    pub fn stop_text(&self, tick: Option<Decimal>) -> Option<String> {
        leg_text(self.loss_points, self.loss_ticks, tick)
    }

    /// [`Self::stop_text`], the target's.
    #[must_use]
    pub fn target_text(&self, tick: Option<Decimal>) -> Option<String> {
        leg_text(self.gain_points, self.gain_ticks, tick)
    }

    /// A rung at the starting distance: in points when the tick is known.
    fn starting(share_percent: Decimal, tick: Option<Decimal>) -> Self {
        let points = tick.map(|tick| tick.saturating_mul(Decimal::from(NEW_RUNG_TICKS)));
        let ticks = tick.is_none().then_some(NEW_RUNG_TICKS);
        Self {
            share_percent,
            gain_ticks: ticks,
            loss_ticks: ticks,
            gain_points: points,
            loss_points: points,
        }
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

fn leg_text(points: Option<Decimal>, ticks: Option<u32>, tick: Option<Decimal>) -> Option<String> {
    match points {
        Some(points) => Some(points.normalize().to_string()),
        None => Some(points_text(ticks?, tick?)),
    }
}

/// Give every points plan a name no other plan has: the two kinds are kept in
/// two files and told apart by name. A tick plan is never renamed.
pub fn distinct_names(plans: &mut [OrderStrategy]) {
    let mut taken: Vec<String> = (plans.iter().filter(|plan| !plan.holds_points()))
        .map(|plan| plan.name.clone())
        .collect();
    for plan in plans.iter_mut().filter(|plan| plan.holds_points()) {
        let base = plan.name.clone();
        let mut next = 2;
        while taken.contains(&plan.name) {
            plan.name = format!("{base} {next}");
            next += 1;
        }
        taken.push(plan.name.clone());
    }
}

impl OrderStrategy {
    /// Whether any leg is kept in points.
    #[must_use]
    pub fn holds_points(&self) -> bool {
        let points = |row: &StrategyRow| row.gain_points.is_some() || row.loss_points.is_some();
        self.rows.iter().any(points)
    }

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
                stop_loss: distance(row.loss_points, row.loss_ticks, tick)
                    .map(|away| offset(side, entry, away, true)),
                take_profit: distance(row.gain_points, row.gain_ticks, tick)
                    .map(|away| offset(side, entry, away, false)),
            });
        }
        Bracket::ladder(&parts).map_err(StrategyError::Ladder)
    }
}

/// A leg's distance from the entry in price: its points snapped to `tick`,
/// never to nothing, else its ticks. The one place a distance meets a tick.
fn distance(points: Option<Decimal>, ticks: Option<u32>, tick: Decimal) -> Option<Decimal> {
    let steps = match points {
        Some(points) => points.checked_div(tick).map_or(Decimal::ONE, |steps| {
            steps
                .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
                .max(Decimal::ONE)
        }),
        None => Decimal::from(ticks?),
    };
    Some(tick.saturating_mul(steps))
}

/// A level `distance` away from `entry`, on the losing side for a stop and the
/// winning side for a target.
fn offset(side: Side, entry: Decimal, distance: Decimal, losing: bool) -> Decimal {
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
    pub fn starter(existing: usize, tick: Option<Decimal>) -> Self {
        Self {
            name: format!("Plan {}", existing + 1),
            rows: vec![StrategyRow::starting(Decimal::ONE_HUNDRED, tick)],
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
    pub fn push_row(&mut self, tick: Option<Decimal>) {
        let assigned: Decimal = self.rows.iter().map(|row| row.share_percent).sum();
        let share = match self.rows.last_mut() {
            Some(last) if assigned >= Decimal::ONE_HUNDRED => {
                let half = (last.share_percent / Decimal::TWO).round_dp(2);
                last.share_percent -= half;
                half
            }
            _ => Decimal::ONE_HUNDRED - assigned,
        };
        self.rows.push(StrategyRow::starting(share, tick));
    }

    /// The plan as the selector's list hints it: `stop / target` in points
    /// for one exit, else how many there are.
    #[must_use]
    pub fn hint(&self, tick: Option<Decimal>) -> String {
        match self.rows.as_slice() {
            [row] if tick.is_some() || self.holds_points() => {
                let dash = |text: Option<String>| text.unwrap_or_else(|| "-".to_owned());
                let (stop, target) = (row.stop_text(tick), row.target_text(tick));
                format!("{} / {}", dash(stop), dash(target))
            }
            [_] => String::new(),
            rows => format!("{} exits", rows.len()),
        }
    }
}

pub const MAX_RUNG_TICKS: u32 = 100_000;

/// The widest a leg typed in points may be.
pub const MAX_LEG_POINTS: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);

/// Which of a rung's two levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    Stop,
    Target,
}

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
    /// One leg's distance in points, replacing its ticks; `None` removes it.
    SetLeg {
        row: usize,
        leg: Leg,
        points: Option<Decimal>,
    },
    /// Split the exit once more, as [`OrderStrategy::push_row`] does, at the
    /// instrument's tick when it is known.
    AddRow(Option<Decimal>),
    RemoveRow(usize),
}

impl StrategyEdit {
    /// A points box as typed: empty is no leg, a positive number its points,
    /// and anything else (a half-typed value) nothing to change.
    #[must_use]
    pub fn leg_typed(row: usize, leg: Leg, text: &str) -> Option<Self> {
        let text = text.trim();
        let points = if text.is_empty() {
            None
        } else {
            Some(text.parse().ok().filter(|points| *points > Decimal::ZERO)?)
        };
        Some(Self::SetLeg { row, leg, points })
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
    /// A distance of zero or less, or past [`MAX_LEG_POINTS`].
    DistanceOutOfRange,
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
            StrategyEdit::SetLeg { row, leg, points } => {
                let valid = |p: Decimal| p > Decimal::ZERO && p <= MAX_LEG_POINTS;
                if !points.is_none_or(valid) {
                    return Err(StrategyEditError::DistanceOutOfRange);
                }
                let row = self.row_mut(row)?;
                let (ticks, held) = match leg {
                    Leg::Stop => (&mut row.loss_ticks, &mut row.loss_points),
                    Leg::Target => (&mut row.gain_ticks, &mut row.gain_points),
                };
                (*ticks, *held) = (None, points);
            }
            StrategyEdit::AddRow(tick) => {
                if self.rows.len() >= MAX_ROWS {
                    return Err(StrategyEditError::RowLimit);
                }
                self.push_row(tick);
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
