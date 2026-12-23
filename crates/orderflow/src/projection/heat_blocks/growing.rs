//! The forming bar's heat, added up as the book arrives.
//!
//! Contract: under a tape a bar draws sums over its time ([`SlotHeat`]), so
//! the newest bar keeps the sums and reductions of its time before the seal
//! and a build reads only the book from there on, whatever the bar's age.
//! What it draws equals one read of the whole bar. Its rows reach a window
//! past the ones asked for on each side, so a small price move carries on.
//! Another history epoch, grouping or reductions switch, a price window
//! outside those rows, book evicted before it was read, or a bar whose end
//! moved back reads the bar whole, counted with its cause
//! ([`HeatBlockStats::open_bar_reads`]). Heat once drawn stays: book evicted
//! after it was read keeps its part of the sums, so a capped bar equals the
//! uncapped one from [`Growing::from_ms`] on. A bar is kept here until its
//! block is sealed, and while the view is elsewhere if it is the newest.
//! Without a tape a bar draws its runs one by one and is read whole.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use rust_decimal::Decimal;

use super::{HeatAsk, HeatBlockStats, SlotHeat, sweep};
use crate::grouping::EffectiveGrouping;
use crate::history::RestingSide;
use crate::interaction::LiquidityEvent;
use crate::projection::model::PriceWindow;
use crate::timeline::SlotSpan;

/// What every kept sum depends on besides its rows, compared by value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    history: u64,
    grouping: EffectiveGrouping,
    events: bool,
}

/// One bar's sums over `[from_ms, cut_ms)`.
#[derive(Debug)]
pub(super) struct Growing {
    /// The first instant the sums hold: the bar's open, or later where the
    /// book before it was gone when the bar was first read.
    pub(super) from_ms: i64,
    pub(super) cut_ms: i64,
    /// The rows the sums hold.
    prices: PriceWindow,
    pub(super) levels: BTreeMap<(Decimal, RestingSide), SlotHeat>,
    events: Vec<LiquidityEvent>,
}

impl Growing {
    /// The reductions before `before_ms` on the rows `ask` draws.
    pub(super) fn events_before(&self, ask: &HeatAsk<'_>, before_ms: i64) -> Vec<LiquidityEvent> {
        let to = (self.events).partition_point(|event| event.timestamp_ms < before_ms);
        let drawn = |event: &&LiquidityEvent| {
            event.price_bucket + ask.grouping.bucket_width > ask.prices.low
                && event.price_bucket < ask.prices.high
        };
        self.events[..to].iter().filter(drawn).cloned().collect()
    }

    /// Add the book of `[cut_ms, to_ms)`.
    fn read_to(&mut self, ask: &HeatAsk<'_>, to_ms: i64, stats: &mut HeatBlockStats) {
        let part = sweep(ask, self.prices, self.cut_ms, to_ms);
        for piece in &part.pieces {
            (self.levels)
                .entry((piece.run.price_bucket, piece.run.side))
                .or_insert_with(SlotHeat::new)
                .add(piece, piece.run.end_ms - piece.run.start_ms);
        }
        for level in self.levels.values_mut() {
            level.forget_outranked();
        }
        self.events.extend(part.events);
        self.cut_ms = to_ms;
        stats.runs_swept = stats.runs_swept.saturating_add(part.runs_read);
    }
}

/// The bars still adding up, by open.
#[derive(Debug, Default)]
pub(super) struct GrowingBars {
    key: Option<Key>,
    /// Why the bars kept before were dropped, until a bar is read again.
    lost: Option<&'static str>,
    bars: BTreeMap<i64, Growing>,
}

impl GrowingBars {
    pub(super) fn get(&self, open_ms: i64) -> Option<&Growing> {
        self.bars.get(&open_ms)
    }

    pub(super) fn remove(&mut self, open_ms: i64) {
        self.bars.remove(&open_ms);
    }

    /// Read what the seal has passed of the newest of `slots` and of those
    /// already adding up, but for the bars a block serves.
    pub(super) fn advance(
        &mut self,
        ask: &HeatAsk<'_>,
        slots: &[SlotSpan],
        (sealed, floor): (Option<i64>, Option<i64>),
        served: impl Fn(&SlotSpan) -> bool,
        stats: &mut HeatBlockStats,
    ) {
        let key = Key {
            history: ask.epoch.history,
            grouping: ask.grouping,
            events: ask.events,
        };
        if let Some(old) = self.key.replace(key).filter(|old| *old != key)
            && !self.bars.is_empty()
        {
            self.bars.clear();
            self.lost = Some(if old.history != key.history {
                "history"
            } else if old.grouping != key.grouping {
                "grouping"
            } else {
                "reductions"
            });
        }
        let newest = self.bars.last_key_value().map(|(open_ms, _)| *open_ms);
        self.bars.retain(|open_ms, _| {
            Some(*open_ms) == newest || slots.iter().any(|slot| slot.start_ms == *open_ms)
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
            if shares || gone || served(slot) {
                self.bars.remove(&open_ms);
                continue;
            }
            let to_ms = sealed.map_or(i64::MIN, |sealed| sealed.min(slot.end_ms));
            if let Some(bar) = self.bars.get(&open_ms) {
                let lost = if slot.end_ms < bar.cut_ms {
                    Some("bar")
                } else if ask.prices.low < bar.prices.low || ask.prices.high > bar.prices.high {
                    Some("prices")
                } else if to_ms > bar.cut_ms && floor.is_some_and(|floor| floor >= bar.cut_ms) {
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
                    let reach = ask.prices.high - ask.prices.low;
                    new.insert(Growing {
                        from_ms: floor.map_or(from_ms, |floor| floor.max(from_ms)),
                        cut_ms: from_ms,
                        prices: PriceWindow {
                            low: ask.prices.low - reach,
                            high: ask.prices.high + reach,
                        },
                        levels: BTreeMap::new(),
                        events: Vec::new(),
                    })
                }
            };
            if to_ms > bar.cut_ms {
                bar.read_to(ask, to_ms, stats);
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
