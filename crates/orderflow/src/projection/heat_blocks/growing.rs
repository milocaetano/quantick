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
use std::ops::Range;

use rust_decimal::Decimal;

use super::{
    BarKey, Fresh, HeatAsk, HeatBlock, HeatBlockStats, SlotHeat, Strongest, slot_summary, sweep,
};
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
    /// The reductions before `before_ms` on the rows `ask` draws.
    pub(super) fn events_before(&self, ask: &HeatAsk<'_>, before_ms: i64) -> Vec<LiquidityEvent> {
        let to = (self.events).partition_point(|event| event.timestamp_ms < before_ms);
        self.on_rows(ask, 0..to)
    }

    /// The reductions among `events` on the rows `ask` draws.
    fn on_rows(&self, ask: &HeatAsk<'_>, events: Range<usize>) -> Vec<LiquidityEvent> {
        let drawn = |event: &&LiquidityEvent| {
            event.price_bucket + ask.grouping.bucket_width > ask.prices.low
                && event.price_bucket < ask.prices.high
        };
        self.events[events].iter().filter(drawn).cloned().collect()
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
}

impl GrowingBars {
    /// The bars whose first book `floor` has passed.
    #[cfg(test)]
    pub(super) fn evicted(&self, floor: i64) -> Self {
        let mut held = self.clone();
        held.bars.retain(|open_ms, _| *open_ms <= floor);
        held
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
        Some((bar.on_rows(ask, from..bar.events.len()), through_ms))
    }

    /// The bars of `slots` adding up, in slot order.
    pub(super) fn within(&self, slots: &[SlotSpan]) -> Vec<Grown<'_>> {
        (slots.iter())
            .filter_map(|slot| Some((*slot, self.bars.get(&slot.start_ms)?)))
            .collect()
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
        let newest = self.bars.last_key_value().map(|(open_ms, _)| *open_ms);
        self.bars.retain(|open_ms, _| {
            Some(*open_ms) == newest || slots.iter().any(|slot| slot.start_ms == *open_ms)
        });
        // As far behind the book as the seal at its nearest, so the print
        // that opens the next bar seldom falls before what was read.
        let reach = (ask.history.config().liquidity_correlation_ms.max(0)).saturating_mul(2);
        let settled_ms = (ask.history.latest_book_ms()).map_or(i64::MIN, |book| {
            book.saturating_sub(reach).saturating_sub(1)
        });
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
            if let Some(bar) = self.bars.get(&open_ms) {
                let lost = if slot.end_ms < bar.cut_ms {
                    Some("bar")
                } else if ask.prices.low < bar.prices.low
                    || ask.prices.high > bar.prices.high
                    || key.runs.is_some() && ask.prices != bar.prices
                {
                    Some("prices")
                } else if bar.cut_ms < slot.end_ms && floor.is_some_and(|floor| floor >= bar.cut_ms)
                {
                    Some("evicted")
                } else {
                    None
                };
                if lost.is_some() {
                    self.bars.remove(&open_ms);
                    self.lost = lost;
                }
            } else if !last {
                continue;
            }
            let from_ms = open_ms.max(ask.start_ms);
            let bar = match self.bars.entry(open_ms) {
                Entry::Occupied(kept) => kept.into_mut(),
                Entry::Vacant(_) if to_ms <= from_ms => continue,
                Entry::Vacant(new) => {
                    stats.read_open_bar(self.lost.take().unwrap_or("new_bar"));
                    let reach = match key.runs {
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
                bar.read_to(ask, to_ms, key.runs.map(|cells| (restarted, cells)), stats);
            }
        }
    }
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

/// The blocks of the bars of `grown` that `closed` passes and are read to
/// their end, and where the heat of the first bar `stored` refuses begins:
/// one whose first book is evicted.
pub(super) fn closed_blocks(
    ask: &HeatAsk<'_>,
    grown: &[Grown<'_>],
    summary: &[(usize, DraftCell)],
    closed: impl Fn(&SlotSpan) -> bool,
    stored: impl Fn(&SlotSpan) -> bool,
) -> (Vec<(BarKey, HeatBlock)>, Option<i64>) {
    let mut held_from_ms: Option<i64> = None;
    let mut blocks = Vec::new();
    for (slot, bar) in grown {
        let held = (!stored(slot)).then_some(bar.from_ms);
        held_from_ms = held_from_ms.or(held);
        if closed(slot) && bar.cut_ms == slot.end_ms {
            let block = HeatBlock {
                end_ms: slot.end_ms,
                summary: slot_summary(summary, slot.index),
                runs: (bar.runs.clone()).closed(ask.history.config().max_visible_cells),
                events: bar.events_before(ask, i64::MAX),
                held_from_ms: held,
            };
            blocks.push(((slot.start_ms, slot.end_ms), block));
        }
    }
    (blocks, held_from_ms)
}
