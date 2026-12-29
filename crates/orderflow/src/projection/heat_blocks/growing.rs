//! The forming bar's heat, added up as the book arrives.
//!
//! Contract: under a tape a bar draws sums over its time ([`SlotHeat`]),
//! without one its runs ([`Strongest`]), so the newest bar keeps the sums or
//! runs and the reductions of the book a little behind the newest and a
//! build reads only from there on, whatever the bar's age
//! and however quiet the tape. What it draws equals one read of the whole
//! bar. Its rows reach a window past the ones asked for on each side, so a
//! small price move carries on; runs are ranked, so theirs are the rows
//! asked for alone. Another history epoch, grouping or
//! reductions switch, a price window outside those rows, book evicted before
//! it was read, or a bar whose end moved back reads the bar whole; so does,
//! at every build, a newest bar that shares its open. Each is counted with
//! its cause ([`HeatBlockStats::open_bar_reads`]).
//!
//! Book evicted from this bar after it was read keeps its part of the sums,
//! so a capped bar equals the uncapped one from [`Growing::from_ms`] on. Its
//! block, once closed, keeps them until its last book is evicted or the
//! price rows move. A bar the eviction reaches only after it closed is still
//! read again from what is left ([`super::floor_ms`]).
//!
//! A bar is kept here until its block is sealed, and while the view is
//! elsewhere if it is the newest.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use rust_decimal::Decimal;

use super::{Fresh, HeatAsk, HeatBlock, HeatBlockStats, SlotHeat, Strongest, sweep};
use crate::grouping::EffectiveGrouping;
use crate::history::RestingSide;
use crate::interaction::LiquidityEvent;
use crate::projection::heat_cells::DraftCell;
use crate::projection::model::PriceWindow;
use crate::timeline::SlotSpan;

/// What every kept sum depends on besides its rows, compared by value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    history: u64,
    grouping: EffectiveGrouping,
    events: bool,
    /// The most runs a bar keeps, without a tape.
    runs: Option<usize>,
}

/// One bar's sums over `[from_ms, cut_ms)`.
#[derive(Debug, Clone)]
pub(super) struct Growing {
    /// The first instant the sums hold: the bar's open, or later where the
    /// book before it was gone when the bar was first read.
    pub(super) from_ms: i64,
    pub(super) cut_ms: i64,
    /// The rows the sums hold.
    prices: PriceWindow,
    /// A tape's sums, empty without one.
    pub(super) levels: BTreeMap<(Decimal, RestingSide), SlotHeat>,
    /// The runs, empty under a tape.
    pub(super) runs: Strongest,
    events: Vec<LiquidityEvent>,
}

impl Growing {
    /// The reductions before `before_ms`, on every row it holds.
    pub(super) fn events_before(&self, before_ms: i64) -> &[LiquidityEvent] {
        let to = (self.events).partition_point(|event| event.timestamp_ms < before_ms);
        &self.events[..to]
    }

    /// The stretch its runs were read over.
    pub(super) fn read(&self) -> Fresh {
        Fresh {
            from_ms: self.from_ms,
            to_ms: self.cut_ms,
            pieces: self.runs.pieces.clone(),
            events: Vec::new(),
            runs_read: 0,
        }
    }

    /// Add the book of `[cut_ms, to_ms)`: its sums, or under `runs` its runs,
    /// dated from the first on, and the most of them kept.
    fn read_to(
        &mut self,
        ask: &HeatAsk<'_>,
        to_ms: i64,
        runs: Option<(i64, usize)>,
        stats: &mut HeatBlockStats,
    ) {
        let part = sweep(ask, self.prices, self.cut_ms, to_ms);
        if let Some((restarted, cells)) = runs {
            (self.runs).add(part.pieces, (self.cut_ms, to_ms), restarted, cells);
        } else {
            for piece in &part.pieces {
                (self.levels)
                    .entry((piece.run.price_bucket, piece.run.side))
                    .or_insert_with(SlotHeat::new)
                    .add(piece, piece.run.end_ms - piece.run.start_ms);
            }
            for level in self.levels.values_mut() {
                level.forget_outranked();
            }
        }
        self.events.extend(part.events);
        self.cut_ms = to_ms;
        stats.runs_swept = stats.runs_swept.saturating_add(part.runs_read);
    }
}

/// A bar adding up and the slot that draws it.
pub(super) type Grown<'a> = (SlotSpan, &'a Growing);

/// The bars still adding up, by open.
#[derive(Debug, Clone, Default)]
pub(super) struct GrowingBars {
    key: Option<Key>,
    /// Why the bars kept before were dropped, until a bar is read again.
    lost: Option<&'static str>,
    bars: BTreeMap<i64, Growing>,
    /// The first and last open of the window last read in pieces: a bar half
    /// read stays while it is in it.
    reading: Option<(i64, i64)>,
}

impl GrowingBars {
    /// The bars whose first book `floor` has passed.
    #[cfg(test)]
    pub(super) fn evicted(&self, floor: i64) -> Self {
        let mut held = self.clone();
        held.bars.retain(|open_ms, _| *open_ms <= floor);
        held
    }

    /// Where the newest bar adding up is read from.
    pub(super) fn newest_from_ms(&self) -> Option<i64> {
        (self.bars.last_key_value()).map(|(_, bar)| bar.from_ms)
    }

    /// The reductions the newest bar adding up holds after `after_ms`, and
    /// the instant it holds them through; `None` when it holds none from
    /// there on the rows `ask` draws.
    pub(super) fn reductions_after(
        &self,
        ask: &HeatAsk<'_>,
        after_ms: i64,
    ) -> Option<(Vec<LiquidityEvent>, i64)> {
        let (_, bar) = self.bars.last_key_value()?;
        let through_ms = bar.cut_ms.saturating_sub(1);
        // Off screen, the bar keeps the rows it was last asked for.
        let rows = bar.prices.low <= ask.prices.low && ask.prices.high <= bar.prices.high;
        if !rows || bar.from_ms.saturating_sub(1) > after_ms || through_ms <= after_ms {
            return None;
        }
        let from = (bar.events).partition_point(|event| event.timestamp_ms <= after_ms);
        let drawn = (bar.events[from..].iter()).filter(|event| ask.draws(event));
        Some((drawn.cloned().collect(), through_ms))
    }

    /// The bar whose sums hold the instant `at_ms` on the rows `ask` draws:
    /// where they start and end, and its reductions.
    pub(super) fn holding(
        &self,
        ask: &HeatAsk<'_>,
        at_ms: i64,
    ) -> Option<(i64, i64, &[LiquidityEvent])> {
        let (_, bar) = self.bars.range(..=at_ms).next_back()?;
        let rows = bar.prices.low <= ask.prices.low && ask.prices.high <= bar.prices.high;
        (rows && bar.from_ms <= at_ms && at_ms < bar.cut_ms).then_some((
            bar.from_ms,
            bar.cut_ms,
            bar.events.as_slice(),
        ))
    }

    /// How far the bar opening at `open_ms` was read.
    pub(super) fn cut_ms(&self, open_ms: i64) -> Option<i64> {
        self.bars.get(&open_ms).map(|bar| bar.cut_ms)
    }

    /// The bars of `slots` adding up, in slot order.
    pub(super) fn within(&self, slots: &[SlotSpan]) -> Vec<Grown<'_>> {
        (slots.iter())
            .filter_map(|slot| Some((*slot, self.bars.get(&slot.start_ms)?)))
            .collect()
    }

    /// The block of the bar in `slot`, read to its end: it adds up no more.
    pub(super) fn close(
        &mut self,
        ask: &HeatAsk<'_>,
        slot: &SlotSpan,
        summary: Vec<DraftCell>,
        held_from_ms: Option<i64>,
    ) -> Option<HeatBlock> {
        let mut bar = self.bars.remove(&slot.start_ms)?;
        bar.events.retain(|event| ask.draws(event));
        Some(HeatBlock {
            end_ms: slot.end_ms,
            summary,
            runs: bar.runs.closed(ask.history.config().max_visible_cells),
            events: bar.events,
            held_from_ms,
        })
    }

    /// Read what arrived of the newest of `slots` and of those already
    /// adding up, but for the bars a block serves; a closed bar the seal has
    /// passed is read to its end, so its block is built in this same build.
    pub(super) fn advance(
        &mut self,
        ask: &HeatAsk<'_>,
        slots: &[SlotSpan],
        (sealed, floor): (Option<i64>, Option<i64>),
        restarted: i64,
        served: impl Fn(&SlotSpan) -> bool,
        stats: &mut HeatBlockStats,
    ) {
        self.open(ask);
        let newest = self.bars.last_key_value().map(|(open_ms, _)| *open_ms);
        let reading = self.reading;
        self.bars.retain(|open_ms, _| {
            Some(*open_ms) == newest
                || slots.iter().any(|slot| slot.start_ms == *open_ms)
                || reading.is_some_and(|(first, last)| (first..=last).contains(open_ms))
        });
        let settled_ms = settled_ms(ask);
        for (at, slot) in slots.iter().enumerate() {
            let last = at + 1 == slots.len();
            let open_ms = slot.start_ms;
            // Bars sharing an open share its time: read as one, as ever.
            let shares = slots
                .get(at + 1)
                .is_some_and(|next| next.start_ms == open_ms)
                || at > 0 && slots[at - 1].start_ms == open_ms;
            let gone = !last && floor.is_some_and(|floor| floor >= slot.end_ms);
            if shares && last {
                stats.read_open_bar("shared_open");
            }
            if shares || gone || served(slot) {
                self.bars.remove(&open_ms);
                continue;
            }
            let sealed = sealed.filter(|sealed| !last && *sealed >= slot.end_ms);
            let to_ms = sealed.unwrap_or(settled_ms).min(slot.end_ms);
            let begun = self.stands(ask, slot, floor);
            if !begun && !last {
                continue;
            }
            self.read_to(ask, (slot, to_ms), (floor, restarted), stats);
            if (!begun || self.lost.is_some()) && self.bars.contains_key(&open_ms) {
                stats.read_open_bar(self.lost.take().unwrap_or("new_bar"));
            }
        }
    }

    /// Whether the bar in `slot` was adding up; one that can no longer be
    /// carried on is dropped, to be read again.
    fn stands(&mut self, ask: &HeatAsk<'_>, slot: &SlotSpan, floor: Option<i64>) -> bool {
        let Some(bar) = self.bars.get(&slot.start_ms) else {
            return false;
        };
        let ranked = self.key.is_some_and(|key| key.runs.is_some());
        let lost = if slot.end_ms < bar.cut_ms {
            Some("bar")
        } else if ask.prices.low < bar.prices.low
            || ask.prices.high > bar.prices.high
            || ranked && ask.prices != bar.prices
        {
            Some("prices")
        } else if bar.cut_ms < slot.end_ms && floor.is_some_and(|floor| floor >= bar.cut_ms) {
            Some("evicted")
        } else {
            return true;
        };
        self.bars.remove(&slot.start_ms);
        self.lost = lost;
        true
    }

    /// Add the book up to `to_ms` to the bar in `slot`, begun if it is not
    /// adding up yet.
    pub(super) fn read_to(
        &mut self,
        ask: &HeatAsk<'_>,
        (slot, to_ms): (&SlotSpan, i64),
        (floor, restarted): (Option<i64>, i64),
        stats: &mut HeatBlockStats,
    ) {
        let runs = self.key.and_then(|key| key.runs);
        let from_ms = slot.start_ms.max(ask.start_ms);
        let bar = match self.bars.entry(slot.start_ms) {
            Entry::Occupied(kept) => kept.into_mut(),
            Entry::Vacant(_) if to_ms <= from_ms => return,
            Entry::Vacant(new) => {
                let reach = match runs {
                    Some(_) => Decimal::ZERO,
                    None => ask.prices.high - ask.prices.low,
                };
                new.insert(Growing {
                    from_ms: floor.map_or(from_ms, |floor| floor.max(from_ms)),
                    cut_ms: from_ms,
                    prices: PriceWindow {
                        low: ask.prices.low - reach,
                        high: ask.prices.high + reach,
                    },
                    levels: BTreeMap::new(),
                    runs: Strongest::default(),
                    events: Vec::new(),
                })
            }
        };
        if to_ms > bar.cut_ms {
            bar.read_to(ask, to_ms, runs.map(|cells| (restarted, cells)), stats);
        }
    }

    /// Open the window of `slots` to be read in pieces.
    pub(super) fn begin_pieces(&mut self, ask: &HeatAsk<'_>, slots: &[SlotSpan]) {
        self.open(ask);
        self.reading =
            (slots.first().zip(slots.last())).map(|(first, last)| (first.start_ms, last.start_ms));
    }

    /// The book of the bar in `slot` still to be added, `[from, to)`: to the
    /// bar's end once `sealed` passed it.
    pub(super) fn unread(
        &mut self,
        ask: &HeatAsk<'_>,
        slot: &SlotSpan,
        (sealed, floor): (Option<i64>, Option<i64>),
    ) -> (i64, i64) {
        let to_ms = (sealed.filter(|sealed| *sealed >= slot.end_ms))
            .unwrap_or_else(|| settled_ms(ask))
            .min(slot.end_ms);
        self.stands(ask, slot, floor);
        let from_ms = slot.start_ms.max(ask.start_ms);
        let from_ms = (self.bars.get(&slot.start_ms)).map_or(from_ms, |bar| bar.cut_ms);
        (from_ms.min(to_ms), to_ms)
    }

    /// Drop every bar when what they were added up under changed.
    fn open(&mut self, ask: &HeatAsk<'_>) {
        let key = Key {
            history: ask.epoch.history,
            grouping: ask.grouping,
            events: ask.events,
            runs: (ask.timeline.lane_start_ms().is_none())
                .then(|| ask.history.config().max_visible_cells),
        };
        if let Some(old) = self.key.replace(key).filter(|old| *old != key)
            && !self.bars.is_empty()
        {
            self.bars.clear();
            self.lost = Some(if old.history != key.history {
                "history"
            } else if old.grouping != key.grouping {
                "grouping"
            } else if old.runs.is_some() != key.runs.is_some() {
                "tape"
            } else if old.runs != key.runs {
                "band_cap"
            } else {
                "reductions"
            });
        }
    }
}

/// As far behind the book as the seal at its nearest, so the print that
/// opens the next bar seldom falls before what was read.
fn settled_ms(ask: &HeatAsk<'_>) -> i64 {
    let reach = (ask.history.config().liquidity_correlation_ms.max(0)).saturating_mul(2);
    (ask.history.latest_book_ms()).map_or(i64::MIN, |book| {
        book.saturating_sub(reach).saturating_sub(1)
    })
}

/// `gaps` without `cuts`, both disjoint `[from, to)` spans in time order.
pub(super) fn without(gaps: Vec<(i64, i64)>, cuts: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut left = Vec::with_capacity(gaps.len() + cuts.len());
    for (mut from, to) in gaps {
        for &(cut_from, cut_to) in cuts {
            if cut_to <= from || cut_from >= to {
                continue;
            }
            if cut_from > from {
                left.push((from, cut_from));
            }
            from = cut_to;
        }
        if from < to {
            left.push((from, to));
        }
    }
    left
}
