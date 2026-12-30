//! The report's numbers worded in the figure the trader reads P&L by.
//!
//! [`ReportView::cut`] aggregates in stored points; [`ReportView::with_pnl`] words
//! that cut through a [`PnlReader`] so the window paints finished strings that cannot
//! disagree with the ticket. [`LedgerTotals`] holds all three figures at once, so a
//! mode switch never re-reads the folder. A walk never crosses currencies or money a
//! trade cannot express: it falls back to grouped points, or plots nothing, and says why.

use crate::report::ledger_rows::Item;
use quantick_engine::Side;
use quantick_engine::civil::CivilDate;
use quantick_engine::civil::fmt_duration;
use quantick_engine::display::display_decimal;
use quantick_trading::{ClosedTrade, Positions, deepest_drawdown};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::sessions::{JournaledTrade, SessionKey, clock_second};
use super::{HistoryRow, ReportView, SessionSource};
use crate::format::{exit_reason_word, position_word};
use crate::pnl::{PnlKey, PnlPrimary, PnlReader, PnlTotal, SymbolPnl, fmt_amount};

/// Why a walk is in grouped points when money was asked for.
const UNSET_FALLBACK: &str = "pt value unset";

/// The realized-equity walk `E_0..E_n` (`E_0 = 0` before the first trade): exact
/// values for the trade list's running total and plot-ready `f32` with bounds for
/// the curve, computed once when the view is cut, never per frame.
pub struct EquityWalk {
    /// `n + 1` exact running totals, in [`Self::primary`].
    pub points: Vec<Decimal>,
    /// The same walk as the curve plots it.
    pub plot: Vec<f32>,
    pub low: f32,
    pub high: f32,
    /// The figure the walk is in.
    pub primary: PnlPrimary,
    /// Its unit, for the axis: `pts`, `pts/ct`, a currency code.
    pub unit: String,
    /// Why the walk is not in money although money was asked for.
    pub fallback: Option<&'static str>,
    /// The deepest drawdown of this walk: peak index, trough index, depth.
    pub drawdown: Option<(usize, usize, Decimal)>,
    /// The instrument a points walk measures, named when other walks
    /// share the report; empty otherwise.
    pub label: String,
}

/// The report's walks, never empty: one per unit that adds up (one currency in money,
/// one instrument in points), and which walk each trade belongs to.
pub struct EquityWalks {
    walks: Vec<EquityWalk>,
    /// Per row, the index of its walk.
    of_row: Vec<usize>,
}

/// What one row's figure adds up with.
#[derive(PartialEq, Eq)]
struct UnitKey {
    primary: PnlPrimary,
    fallback: Option<&'static str>,
    /// The currency code in money; the price unit's suffix in points.
    unit: String,
    /// The instrument a points figure measures; empty in money.
    instrument: String,
}

impl UnitKey {
    fn of(row: &HistoryRow, pnl: PnlReader<'_>, chosen: PnlPrimary) -> Self {
        let units = pnl.book.units(&row.symbol);
        match (chosen, units.money) {
            (PnlPrimary::Money, Some(money)) => Self {
                primary: PnlPrimary::Money,
                fallback: None,
                unit: money.currency.code().to_string(),
                instrument: String::new(),
            },
            _ => Self {
                primary: match chosen {
                    PnlPrimary::Money => PnlPrimary::PointsTimesQty,
                    points => points,
                },
                fallback: (chosen == PnlPrimary::Money).then_some(UNSET_FALLBACK),
                unit: units.unit_suffix(),
                instrument: units.family.unwrap_or(&row.symbol).to_owned(),
            },
        }
    }
}

impl EquityWalks {
    /// One walk over every row.
    #[must_use]
    pub fn single(walk: EquityWalk) -> Self {
        Self {
            of_row: vec![0; walk.points.len().saturating_sub(1)],
            walks: vec![walk],
        }
    }

    /// The walks of `rows` in the figure the trader reads P&L by. Each
    /// spans every row, flat where another unit's trade closes, so trade
    /// `k` sits at the same x on every curve; a sum across units is never
    /// drawn. Money asked of a trade with no point value walks its points
    /// and says why. `total` is `pnl`'s sum of the same rows.
    #[must_use]
    pub fn read(rows: &[HistoryRow], pnl: PnlReader<'_>, total: &PnlTotal) -> Self {
        let positions = super::positions::of_rows(rows);
        let chosen = pnl.settings.primary(total.money().is_some());
        let mut keys: Vec<UnitKey> = Vec::new();
        let of_row: Vec<usize> = rows
            .iter()
            .map(|row| {
                let key = UnitKey::of(row, pnl, chosen);
                keys.iter()
                    .position(|seen| *seen == key)
                    .unwrap_or_else(|| {
                        keys.push(key);
                        keys.len() - 1
                    })
            })
            .collect();
        if keys.is_empty() {
            let walk = EquityWalk::walk([], chosen, total.unit_label(chosen));
            return Self::single(walk);
        }
        let several = keys.len() > 1;
        let walks = keys
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let mine = |at: &usize| *at == index;
                let unit = pnl
                    .sum(
                        rows.iter()
                            .zip(&of_row)
                            .filter(|(_, at)| mine(at))
                            .map(|(row, _)| (row.symbol.as_str(), &row.trade)),
                    )
                    .unit_label(key.primary);
                let values = rows
                    .iter()
                    .zip(&of_row)
                    .enumerate()
                    .map(|(exit, (row, at))| {
                        // An exit's share of its position: the average per
                        // contract is over everything the position closed.
                        let share = ClosedTrade {
                            quantity: positions.holding(exit).total.quantity,
                            ..row.trade.clone()
                        };
                        mine(at)
                            .then(|| pnl.value(&row.symbol, &share, key.primary))
                            .flatten()
                            .unwrap_or_default()
                    });
                let mut walk = EquityWalk::walk(values, key.primary, unit);
                walk.fallback = key.fallback;
                if several {
                    walk.label.clone_from(&key.instrument);
                }
                walk
            })
            .collect();
        Self { walks, of_row }
    }

    /// Every walk, the first trade's unit first.
    #[must_use]
    pub fn walks(&self) -> &[EquityWalk] {
        &self.walks
    }

    /// The walk `E_k` is read on: trade `k`'s own, the first before any.
    #[must_use]
    pub fn walk_at(&self, k: usize) -> &EquityWalk {
        let index = k
            .checked_sub(1)
            .and_then(|row| self.of_row.get(row))
            .copied()
            .unwrap_or(0);
        &self.walks[index]
    }

    /// `E_k` on trade `k`'s own walk, as the EQUITY cell reads it.
    #[must_use]
    pub fn text(&self, k: usize) -> String {
        self.walk_at(k).text(k)
    }

    /// `E_k` on trade `k`'s own walk, for the cell's colour.
    #[must_use]
    pub fn value(&self, k: usize) -> Decimal {
        self.walk_at(k).points.get(k).copied().unwrap_or_default()
    }

    /// The sign every walk ends on, or zero where they disagree.
    #[must_use]
    pub fn ends_tint(&self) -> Decimal {
        let ends = || self.walks.iter().filter_map(|walk| walk.points.last());
        if ends().all(|end| *end > Decimal::ZERO) {
            Decimal::ONE
        } else if ends().all(|end| *end < Decimal::ZERO) {
            Decimal::NEGATIVE_ONE
        } else {
            Decimal::ZERO
        }
    }

    /// Each walk's end side by side: the net of units that never add up.
    #[must_use]
    pub fn ends_text(&self) -> String {
        self.walks
            .iter()
            .map(|walk| {
                let end = walk.text(walk.points.len().saturating_sub(1));
                if walk.label.is_empty() {
                    end
                } else {
                    format!("{end} {}", walk.label)
                }
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

impl EquityWalk {
    /// The walk in stored points, the journal's own figure.
    #[must_use]
    pub fn of(rows: &[HistoryRow]) -> Self {
        Self::walk(
            rows.iter().map(|row| row.trade.net_points()),
            PnlPrimary::PointsTimesQty,
            "pts".to_owned(),
        )
    }

    /// The running total of `values`, in `primary` read as `unit`.
    #[must_use]
    pub fn walk(
        values: impl IntoIterator<Item = Decimal>,
        primary: PnlPrimary,
        unit: String,
    ) -> Self {
        let mut points = vec![Decimal::ZERO];
        let mut plot = vec![0.0_f32];
        let (mut low, mut high) = (0.0_f32, 0.0_f32);
        let mut sum = Decimal::ZERO;
        for value in values {
            sum = sum.saturating_add(value);
            points.push(sum);
            let as_f32 = sum.to_f64().unwrap_or_default() as f32;
            low = low.min(as_f32);
            high = high.max(as_f32);
            plot.push(as_f32);
        }
        Self {
            drawdown: deepest_drawdown(&points),
            points,
            plot,
            low,
            high,
            primary,
            unit,
            fallback: None,
            label: String::new(),
        }
    }

    /// `E_k` in the walk's figure and unit; flat past the end.
    #[must_use]
    pub fn text(&self, k: usize) -> String {
        let value = self.points.get(k).copied().unwrap_or_default();
        fmt_amount(value, self.primary, &self.unit)
    }

    /// The curve's caption: what it plots, in which unit, and why when that
    /// is not the figure the trader chose.
    #[must_use]
    pub fn caption(&self) -> String {
        let mut caption = "REALIZED EQUITY".to_owned();
        if !self.label.is_empty() {
            caption.push_str(" · ");
            caption.push_str(&self.label);
        }
        if !self.unit.is_empty() {
            caption.push_str(" · ");
            caption.push_str(&self.unit);
        }
        if let Some(why) = self.fallback {
            caption.push_str(&format!(" ({why})"));
        }
        caption
    }

    /// The deepest drawdown's depth, as the chip on the curve reads it.
    #[must_use]
    pub fn drawdown_text(&self) -> String {
        let depth = self.drawdown.map_or(Decimal::ZERO, |(_, _, depth)| depth);
        fmt_amount(-depth, self.primary, &self.unit)
    }
}

impl ReportView {
    /// This cut worded through `pnl`: each row, the net and the equity
    /// walk in the figure the trader reads P&L by.
    #[must_use]
    pub fn with_pnl(mut self, pnl: PnlReader<'_>) -> Self {
        let total = pnl.sum(self.positions.all().iter().map(|position| {
            let symbol = self.rows[position.exits[0]].symbol.as_str();
            (symbol, &position.total)
        }));
        self.equity = EquityWalks::read(&self.rows, pnl, &total);
        self.pnl_rows = self
            .rows
            .iter()
            .map(|row| pnl.trade_split(&row.symbol, row.trade.net_points(), row.trade.quantity))
            .collect();
        if self.equity.walks().len() > 1 {
            // Units that never add up: the net is each walk's end, the
            // other figure behind it, and the colour only where all agree.
            let other = match self.equity.walks()[0].primary {
                PnlPrimary::Money => PnlPrimary::PointsPerContract,
                _ => PnlPrimary::Money,
            };
            self.net_text = (self.equity.ends_text(), total.fmt(other));
            self.net_tint = self.equity.ends_tint();
        } else {
            self.net_text = pnl.word_split(&total);
            self.net_tint = pnl.tint(&total);
        }
        self.pnl_key = Some(pnl.key());
        self
    }

    /// Whether this view was worded by a reader that still reads the same.
    #[must_use]
    pub fn worded_by(&self, pnl: PnlReader<'_>) -> bool {
        self.pnl_key.as_ref().is_some_and(|key| pnl.wrote(key))
    }

    /// Row `index` as `(primary, secondary)`; empty strings before [`Self::with_pnl`].
    #[must_use]
    pub fn trade_split(&self, index: usize) -> (&str, &str) {
        self.pnl_rows
            .get(index)
            .map_or(("", ""), |(lead, behind)| (lead.as_str(), behind.as_str()))
    }

    /// Row `index` as one line for hovers and curve callouts; empty before [`Self::with_pnl`].
    #[must_use]
    pub fn trade_text(&self, index: usize) -> String {
        let (lead, behind) = self.trade_split(index);
        if behind.is_empty() {
            lead.to_owned()
        } else {
            format!("{lead} · {behind}")
        }
    }

    /// Trade `ordinal`'s row in the trade list, cell by cell in
    /// `TRADE_LIST_COLUMNS` order, each with the ink it is painted in.
    #[must_use]
    pub fn trade_cells(&self, ordinal: usize) -> [ListCell; 11] {
        let row = &self.rows[ordinal];
        let trade = &row.trade;
        let index = ordinal + 1;
        let (lead, behind) = self.trade_split(ordinal);
        let (source, source_ink) = source_cell(row.source);
        [
            // Exits of one position share its number.
            ListCell::plain(
                format!("{}", self.positions.ordinal(ordinal) + 1),
                CellInk::Faint,
            ),
            ListCell::plain(
                CivilDate::from_ms(trade.closed_ms, self.tz).iso(),
                CellInk::Primary,
            ),
            ListCell::plain(clock_second(trade.closed_ms, self.tz), CellInk::Muted),
            ListCell::plain(row.symbol.clone(), CellInk::Primary),
            ListCell::plain(
                format!(
                    "{} {}",
                    position_word(trade.side),
                    display_decimal(trade.quantity)
                ),
                CellInk::Side(trade.side),
            ),
            ListCell::plain(
                format!(
                    "{} → {}",
                    display_decimal(trade.entry_price),
                    display_decimal(trade.exit_price)
                ),
                CellInk::Muted,
            ),
            ListCell::plain(held(trade), CellInk::Muted),
            ListCell::plain(exit_reason_word(trade.exit_reason), CellInk::Muted),
            ListCell {
                text: lead.to_owned(),
                sub: behind.to_owned(),
                ink: CellInk::Outcome(trade.net_points()),
            },
            ListCell::plain(
                self.equity.text(index),
                CellInk::Outcome(self.equity.value(index)),
            ),
            ListCell::plain(source, source_ink),
        ]
    }

    /// Trade `ordinal`'s hover: the row's complete facts, the session source
    /// included, which is never guessed. Spelled with words, not an arrow: a
    /// hover card is drawn in the proportional UI font, which has no glyph
    /// for → and paints a tofu box.
    #[must_use]
    pub fn trade_hover(&self, ordinal: usize) -> String {
        let row = &self.rows[ordinal];
        let trade = &row.trade;
        format!(
            "#{} · {} {} · {} to {} · {} · {} · held {} · {}",
            self.positions.ordinal(ordinal) + 1,
            position_word(trade.side),
            display_decimal(trade.quantity),
            display_decimal(trade.entry_price),
            display_decimal(trade.exit_price),
            self.trade_text(ordinal),
            exit_reason_word(trade.exit_reason),
            held(trade),
            source_cell(row.source).0,
        )
    }
}

/// One cell of the performance report's trade list: its primary text, an
/// optional quieter line below it (used by the P&L column), and its ink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListCell {
    pub text: String,
    pub sub: String,
    pub ink: CellInk,
}

impl ListCell {
    #[must_use]
    pub fn plain(text: String, ink: CellInk) -> Self {
        Self {
            text,
            sub: String::new(),
            ink,
        }
    }
}

/// The ink a trade-list cell is painted in; the window maps it to its palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellInk {
    Faint,
    Primary,
    Muted,
    /// The trade's side colour.
    Side(Side),
    /// A gain or loss, coloured by this figure's sign.
    Outcome(Decimal),
    /// A fact that needs a second look: a broker account or a replay.
    Warn,
}

/// How long `trade` was held.
fn held(trade: &ClosedTrade) -> String {
    fmt_duration(trade.closed_ms.saturating_sub(trade.opened_ms))
}

/// The session source cell: a broker account and a replay are warned, a
/// live sim and an unrecorded feed are not.
fn source_cell(source: Option<SessionSource>) -> (String, CellInk) {
    match source {
        Some(source @ SessionSource::Broker(_)) => {
            (format!("Broker {}", source.account_label()), CellInk::Warn)
        }
        Some(SessionSource::Live) => ("Sim live".to_owned(), CellInk::Faint),
        Some(SessionSource::Replay) => ("Sim replay".to_owned(), CellInk::Warn),
        None => ("Sim (feed unknown)".to_owned(), CellInk::Faint),
    }
}

/// The ledger's totals over every saved trade in scope, summed when the folder is
/// read, never per frame, and held in every figure so a mode switch re-reads nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerTotals {
    pub trades: usize,
    pub wins: usize,
    pub net: PnlTotal,
    /// What [`Self::of_rows`] was worded under; `None` for a sum that is
    /// not kept across frames.
    worded: Option<PnlKey>,
}

impl LedgerTotals {
    /// Each exit, in closing order, with the symbol it is worded by and the
    /// session file it is in; a position's exits count as one trade.
    pub fn of<'s, 't>(
        exits: impl IntoIterator<Item = (SymbolPnl<'s>, Option<&'s SessionKey>, &'t ClosedTrade)>,
    ) -> Self {
        let exits: Vec<_> = exits.into_iter().collect();
        let journals = exits
            .iter()
            .map(|&(pnl, session, trade)| ((pnl.symbol, session), trade));
        let positions = Positions::group(journals);
        let tally = positions.tally();
        let mut totals = Self {
            trades: tally.count as usize,
            wins: tally.wins as usize,
            ..Self::default()
        };
        for position in positions.all() {
            exits[position.exits[0]]
                .0
                .add_to(&mut totals.net, &position.total);
        }
        totals
    }

    /// Saved rows, each worded by its own symbol folder.
    pub fn of_rows<'r>(pnl: PnlReader<'_>, rows: impl IntoIterator<Item = &'r HistoryRow>) -> Self {
        let mut totals = Self::of(
            rows.into_iter()
                .map(|row| (pnl.of(&row.symbol), row.session.as_ref(), &row.trade)),
        );
        totals.worded = Some(pnl.key());
        totals
    }

    /// These saved totals, summed again from `rows` when `pnl` no longer reads as it did
    /// (a declared point value, the mode or the feed changed).
    pub fn reworded(&mut self, pnl: PnlReader<'_>, rows: Option<&[HistoryRow]>) -> &Self {
        let stale = self.worded.as_ref().is_some_and(|key| !pnl.wrote(key));
        if let (true, Some(rows)) = (stale, rows) {
            *self = Self::of_rows(pnl, rows);
        }
        self
    }

    /// One symbol's exits of one journal.
    pub fn of_trades<'t>(
        pnl: PnlReader<'t>,
        symbol: &'t str,
        trades: impl IntoIterator<Item = &'t ClosedTrade>,
    ) -> Self {
        Self::of(
            trades
                .into_iter()
                .map(|trade| (pnl.of(symbol), None, trade)),
        )
    }

    /// The two sets the strip adds up: what is saved on disk and what this
    /// session has closed since.
    #[must_use]
    pub fn plus(&self, other: &Self) -> Self {
        let mut net = self.net.clone();
        net.merge(&other.net);
        Self {
            trades: self.trades + other.trades,
            wins: self.wins + other.wins,
            net,
            worded: self.worded.clone().or_else(|| other.worded.clone()),
        }
    }

    /// Whole-percent win rate, rounded as the headline tile rounds it;
    /// `None` when there is nothing to divide by.
    #[must_use]
    pub fn win_rate(&self) -> Option<usize> {
        let rate = Positions::whole_win_rate(self.wins as u64, self.trades as u64)?;
        usize::try_from(rate).ok()
    }

    /// The strip's count line: trades and win rate over everything in
    /// scope, and how many are listed while saved pages are still held back.
    #[must_use]
    pub fn summary(&self, held_back: bool, rows_listed: usize) -> String {
        let win_rate = self
            .win_rate()
            .map_or_else(String::new, |rate| format!(" · {rate}% win"));
        let scope = if held_back {
            format!(" · {rows_listed} listed")
        } else {
            String::new()
        };
        format!("{} trades{win_rate}{scope}", self.trades)
    }

    /// The strip's totals over everything *in scope*, not just the revealed page, so the
    /// strip does not swing as pages are revealed. Unfiltered: the saved totals plus this
    /// session's own closes; a filter narrows the scope, and the strip follows it.
    pub fn in_scope<'t>(
        &mut self,
        pnl: PnlReader<'t>,
        rows: Option<&[HistoryRow]>,
        scope: LedgerScopeTotals<'_, 't>,
    ) -> Self {
        match scope {
            LedgerScopeTotals::Whole { symbol, own, at } => {
                // Each close counts within the session file it was written to.
                let own = Self::of(own.iter().enumerate().map(|(index, trade)| {
                    let session = at.get(index).and_then(Option::as_ref);
                    (pnl.of(symbol), session.map(|at| &at.session), trade)
                }));
                self.reworded(pnl, rows).plus(&own)
            }
            LedgerScopeTotals::Cut { kept, live } => {
                let rows = rows.unwrap_or_default();
                let kept = kept.iter().flatten();
                let kept = Self::of_rows(pnl, kept.filter_map(|&index| rows.get(index)));
                kept.plus(&Self::of(live))
            }
        }
    }
}

/// What [`LedgerTotals::in_scope`] sums besides the saved totals.
pub enum LedgerScopeTotals<'a, 't> {
    /// No filter: this session's closes, all on the chart's `symbol`.
    Whole {
        symbol: &'t str,
        own: &'t [ClosedTrade],
        at: &'t [Option<JournaledTrade>],
    },
    /// A filter cut the list: the saved positions it `kept`, as their rows,
    /// and the `live` exits it let through, as [`LedgerTotals::of`] takes them.
    Cut {
        kept: &'a [Vec<usize>],
        live: Vec<(SymbolPnl<'a>, Option<&'a SessionKey>, &'t ClosedTrade)>,
    },
}

impl<'a, 't> LedgerScopeTotals<'a, 't>
where
    't: 'a,
{
    /// The strip's scope: every close of this session, or, once a filter has
    /// cut the list, the positions it `kept` and the `live` rows it let in.
    #[must_use]
    pub fn over(
        filtered: bool,
        symbol: &'t str,
        own: &'t [ClosedTrade],
        at: &'t [Option<JournaledTrade>],
        kept: &'a [Vec<usize>],
        live: &[Item<'t>],
    ) -> Self
    where
        'a: 't,
    {
        if !filtered {
            return Self::Whole { symbol, own, at };
        }
        let live = live
            .iter()
            .flat_map(|item| &item.exits)
            .map(|exit| (exit.meta.pnl, exit.meta.session, exit.trade));
        Self::Cut {
            kept,
            live: live.collect(),
        }
    }
}

#[cfg(test)]
#[path = "readout_tests.rs"]
mod readout_tests;
