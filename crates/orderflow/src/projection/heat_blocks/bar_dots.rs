//! Each bar's volume dots and reductions, matched once and added to as the
//! book and the prints arrive.
//!
//! Contract: with the tape closed a bar's prints are matched with the
//! reductions around them in time order, from [`CONTEXT_REACHES`] before its
//! open to a match's reach past its end. It is final then: neither the window, the bar that
//! follows nor a later view matches it again. Until then it is an open bar:
//! what is matched is kept, and every frame matches the rest over it
//! ([`BarDots::drawn`]). In pieces or at once, the result equals one match of
//! the whole tape ([`correlate_further`]).
//!
//! A print that comes late to a bar that read past it starts that bar anew,
//! and no other; so do another price row window, dot level, size scale or
//! coverage. A bar keeps what it was matched with when its first book or
//! prints are evicted: its reductions are drawn from the eviction on, its
//! dots not at all ([`DotHorizon`]). Owner: the settled half's build
//! ([`crate::projection::project_settled_grouped`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;

use super::growing::GrowingBars;
use super::reductions::swept;
use super::{BarKey, ColourKey, HeatAsk, HeatBlock, HeatBlocks, drop_foreign, floor_ms};
use crate::grouping::EffectiveGrouping;
use crate::history::CoverageSegment;
use crate::interaction::{
    AggressionCluster, ClusterFold, LiquidityEvent, cluster_aggressions, correlate_further,
    matchable, sort_clusters,
};
use crate::projection::ReductionFloor;
use crate::projection::dots::{DotHorizon, VolumeDots, level_at, native_grouping, place_dot};
use crate::projection::model::{HandedReductions, PriceWindow};
use crate::timeline::SlotSpan;
use crate::{HeatmapConfig, LiquidityHistory};

/// The longest stretch of a bar matched at once.
const STRETCH_MS: i64 = 30_000;

/// How many times a match's reach before a bar's open its match begins: a
/// reduction takes from the prints within reach, and what it leaves changes
/// what the next one takes. A bound in practice, not a proof: a longer chain
/// of matches is cut, for every view at the same instant.
const CONTEXT_REACHES: i64 = 8;

/// A tape silent this long behind the book holds back no match.
const QUIET_MS: i64 = 5_000;

/// The runs of a bar whose book is read that cost what one unread run does:
/// only its reductions are passed over.
pub(super) const READ_RUNS: usize = 16;

/// What matching a stretch reads besides its prints and reductions.
#[derive(Clone, Copy)]
pub(in crate::projection) struct DotPass<'a> {
    pub(in crate::projection) history: &'a LiquidityHistory,
    coverage: &'a [CoverageSegment],
    pub(in crate::projection) slots: EffectiveGrouping,
    pub(in crate::projection) dots: &'a VolumeDots,
}

impl<'a> DotPass<'a> {
    pub(in crate::projection) fn new(
        history: &'a LiquidityHistory,
        coverage: &'a [CoverageSegment],
        slots: EffectiveGrouping,
        dots: &'a VolumeDots,
    ) -> Self {
        Self {
            history,
            coverage,
            slots,
            dots,
        }
    }

    fn reach_ms(&self) -> i64 {
        reach_ms(self.history.config())
    }
}

fn reach_ms(config: &HeatmapConfig) -> i64 {
    config.liquidity_correlation_ms.max(0)
}

/// One bar's prints matched with the reductions up to an instant.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BarDots {
    open_ms: i64,
    /// Past the last instant that is the bar's; the end of time while it forms.
    end_ms: i64,
    /// Where the match began.
    from_ms: i64,
    /// Every reduction before it is matched.
    through_ms: i64,
    /// Every print before it is in the tail or in a dot.
    prints_to_ms: i64,
    /// The prints a later reduction can still take from, in time order.
    tail: Vec<AggressionCluster>,
    /// The others, added up by coverage and level.
    dots: BTreeMap<(Option<u64>, Decimal), ClusterFold>,
    /// The bar's dots once it is final.
    done: Option<Arc<Vec<AggressionCluster>>>,
    /// The bar's reductions the display keeps, in time order.
    events: HandedReductions,
}

/// The dots and reductions a frame draws of one bar.
pub(in crate::projection) type DrawnBar = (Vec<AggressionCluster>, HandedReductions);

impl BarDots {
    fn begin((open_ms, end_ms): BarKey, from_ms: i64) -> Self {
        Self {
            open_ms,
            end_ms,
            from_ms,
            through_ms: from_ms,
            prints_to_ms: from_ms,
            tail: Vec::new(),
            dots: BTreeMap::new(),
            done: None,
            events: HandedReductions::default(),
        }
    }

    /// Whether nothing can change it any more.
    pub(in crate::projection) fn is_done(&self) -> bool {
        self.done.is_some()
    }

    /// Every reduction before it is matched.
    pub(in crate::projection) fn through_ms(&self) -> i64 {
        self.through_ms
    }

    /// Match the reductions in `[through_ms, to_ms)`, given in time order by
    /// `each`, with the prints up to a reach past them, clustered over
    /// `cluster_ms`.
    fn read_to(
        &mut self,
        pass: DotPass<'_>,
        to_ms: i64,
        cluster_ms: i64,
        each: impl FnOnce(&mut dyn FnMut(&LiquidityEvent)),
    ) -> usize {
        let reach = pass.reach_ms();
        // The bar's last reductions take from the prints a reach past its end.
        let last_ms = self.end_ms.saturating_add(reach.saturating_mul(2));
        let next_ms = to_ms.saturating_add(reach);
        let unread = self.prints_to_ms..next_ms.min(last_ms);
        let prints = (pass.history.aggressions_between(unread.start, None))
            .filter(|print| unread.contains(&print.timestamp_ms));
        let before = self.tail.len();
        (self.tail).extend(cluster_aggressions(
            prints,
            pass.coverage,
            pass.slots,
            cluster_ms,
        ));
        let read = self.tail.len() - before;
        self.prints_to_ms = next_ms;
        // A full book reduces thousands of times more often than it trades.
        let near = matchable(&self.tail, reach);
        let mut floor = ReductionFloor::new(pass.history);
        let mut events = Vec::new();
        each(&mut |event| {
            if floor.shows(event) || near(event) {
                events.push(event.clone());
            }
        });
        correlate_further(&mut events, &mut self.tail, reach);
        let bar = self.open_ms..self.end_ms;
        events.retain(|event| bar.contains(&event.timestamp_ms) && floor.shows(event));
        self.events.extend(events);
        self.through_ms = to_ms;
        let settled_ms = to_ms.saturating_sub(reach);
        let settled = match to_ms {
            i64::MAX => self.tail.len(),
            _ => (self.tail).partition_point(|cluster| cluster.first_timestamp_ms < settled_ms),
        };
        let width = (pass.dots).level_width(false, native_grouping(pass.history.config()));
        for cluster in self.tail.drain(..settled) {
            if !bar.contains(&cluster.first_timestamp_ms) {
                continue;
            }
            let key = (cluster.generation, level_at(cluster.price, width));
            match self.dots.get_mut(&key) {
                Some(dot) => dot.push(cluster),
                None => {
                    self.dots.insert(key, ClusterFold::new(cluster));
                }
            }
        }
        read
    }

    /// The bar's dots, everything read added up; it holds none after.
    fn take_dots(&mut self, pass: DotPass<'_>) -> Vec<AggressionCluster> {
        let native = native_grouping(pass.history.config());
        let mut dots: Vec<AggressionCluster> = (std::mem::take(&mut self.dots).into_values())
            .filter_map(|dot| place_dot(dot.finish(), false, pass.dots, native))
            .collect();
        sort_clusters(&mut dots);
        dots
    }

    /// What a frame draws of the bar: what is kept, and over it what arrived
    /// since, `rest` being the reductions from [`Self::through_ms`] on. While
    /// its book is still read (not `whole`) the prints after are only added up.
    pub(in crate::projection) fn drawn<'e>(
        &self,
        pass: DotPass<'_>,
        rest: impl Iterator<Item = &'e LiquidityEvent>,
        whole: bool,
    ) -> DrawnBar {
        let history = pass.history;
        let shown = DotHorizon::of(history).keeps(self.open_ms);
        let after_ms = floor_ms(history).filter(|floor| *floor >= self.open_ms);
        let mut events = self.events.clone();
        let dots = match &self.done {
            Some(done) if shown => done.to_vec(),
            Some(_) => Vec::new(),
            None => {
                let mut all = self.clone();
                let cluster_ms = if whole { 0 } else { i64::MAX };
                all.read_to(pass, i64::MAX, cluster_ms, |add| {
                    rest.filter(|event| event.timestamp_ms >= self.through_ms)
                        .for_each(add);
                });
                events = all.events.clone();
                if shown {
                    all.take_dots(pass)
                } else {
                    Vec::new()
                }
            }
        };
        if let Some(after_ms) = after_ms {
            events.drop_through(after_ms);
        }
        (dots, events)
    }
}

/// Everything a kept bar depends on besides the tape and the book.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    slots: EffectiveGrouping,
    prices: PriceWindow,
    level_ticks: i64,
    colour: ColourKey,
}

/// The bars matched so far, by span; a forming bar has no end yet.
#[derive(Debug, Default)]
pub(super) struct KeptDots {
    key: Option<Key>,
    /// The history's print count at the last build.
    recorded: u64,
    bars: BTreeMap<BarKey, Arc<BarDots>>,
}

/// The kept reductions of the bars read, and of the one adding up.
#[derive(Clone, Copy)]
struct Reductions<'a> {
    blocks: &'a BTreeMap<BarKey, Arc<HeatBlock>>,
    growing: &'a GrowingBars,
}

impl Reductions<'_> {
    /// Every reduction in `[from_ms, to_ms)` on `ask`'s rows, in time order:
    /// a bar's own where one holds them, the book elsewhere.
    fn each(
        self,
        ask: &HeatAsk<'_>,
        (from_ms, to_ms): (i64, i64),
        add: &mut dyn FnMut(&LiquidityEvent),
    ) {
        let floor = floor_ms(ask.history).unwrap_or(i64::MIN);
        let mut at_ms = from_ms.max(floor.saturating_add(1));
        while ask.events && at_ms < to_ms {
            let closed = || {
                let last = self.blocks.range(..=(at_ms, i64::MAX)).next_back();
                let (&(open_ms, end_ms), block) = last?;
                (block.held_from_ms.is_none() && at_ms < end_ms).then_some((
                    open_ms,
                    end_ms,
                    block.events.as_slice(),
                ))
            };
            if let Some((_, end_ms, events)) = self.growing.holding(ask, at_ms).or_else(closed) {
                let at = |ms: i64| events.partition_point(|event| event.timestamp_ms < ms);
                let end_ms = end_ms.min(to_ms);
                (events[at(at_ms)..at(end_ms)].iter())
                    .filter(|event| ask.draws(event))
                    .for_each(&mut *add);
                at_ms = end_ms;
            } else {
                let next = self
                    .blocks
                    .range((at_ms.saturating_add(1), i64::MIN)..)
                    .next();
                let end_ms = next.map_or(to_ms, |(&(open_ms, _), _)| open_ms.min(to_ms));
                let (events, _) = swept(ask, at_ms.saturating_sub(1), end_ms.saturating_sub(1));
                events.iter().for_each(&mut *add);
                at_ms = end_ms;
            }
        }
    }
}

impl KeptDots {
    /// Forget what the settings or a late print changed.
    fn refresh(&mut self, ask: &HeatAsk<'_>, dots: &VolumeDots) {
        let history = ask.history;
        let key = Some(Key {
            slots: ask.grouping,
            prices: ask.prices,
            level_ticks: dots.candle_level_ticks,
            colour: ColourKey::of(history, ask.epoch),
        });
        let now = history.counters().aggressions_recorded;
        let fresh = now.checked_sub(std::mem::replace(&mut self.recorded, now));
        let kept = history.aggression_count();
        let fresh = (fresh.and_then(|fresh| usize::try_from(fresh).ok()))
            .filter(|fresh| *fresh <= kept && self.key == key);
        self.key = key;
        let Some(fresh) = fresh else {
            self.bars.clear();
            return;
        };
        for print in history.aggressions().skip(kept - fresh) {
            (self.bars)
                .retain(|_, bar| !(bar.from_ms..bar.prints_to_ms).contains(&print.timestamp_ms));
        }
        // Nothing of them is drawn again.
        let horizon = DotHorizon::of(history);
        let floor = floor_ms(history);
        self.bars.retain(|(open_ms, end_ms), _| {
            horizon.keeps(*open_ms) || ask.events && floor.is_none_or(|floor| *end_ms > floor)
        });
    }

    /// Give a bar kept with another end the one it has now, unless it was
    /// read past either.
    fn follow(&mut self, (open_ms, end_ms): BarKey) {
        if self.bars.contains_key(&(open_ms, end_ms)) {
            return;
        }
        let span = (open_ms, i64::MIN)..=(open_ms, i64::MAX);
        let kept =
            (self.bars.range(span)).find(|(_, bar)| bar.through_ms <= bar.end_ms.min(end_ms));
        if let Some(key) = kept.map(|(key, _)| *key)
            && let Some(mut bar) = self.bars.remove(&key)
        {
            Arc::make_mut(&mut bar).end_ms = end_ms;
            self.bars.insert((open_ms, end_ms), bar);
        }
    }
}

/// The instant before which every reduction, and every print within reach of
/// one, has arrived.
fn arrived_ms(ask: &HeatAsk<'_>) -> i64 {
    let history = ask.history;
    let reach = reach_ms(history.config());
    let newest_ms = history.latest_ms().unwrap_or(i64::MIN);
    let prints_ms = (history.latest_print_ms().unwrap_or(i64::MIN))
        .max(newest_ms.saturating_sub(QUIET_MS))
        .saturating_sub(reach);
    // A book cut off tells no more of what it covered.
    let recording = (ask.coverage.last()).is_some_and(|segment| segment.end_ms.is_none());
    match history.latest_book_ms().filter(|_| ask.events && recording) {
        Some(book_ms) => prints_ms.min(
            book_ms
                .saturating_sub(reach.saturating_mul(2))
                .saturating_sub(1),
        ),
        None => prints_ms,
    }
}

impl HeatBlocks {
    /// Each bar of `slots` that draws dots: its position and its span, the
    /// forming one's without end.
    fn dot_spans(ask: &HeatAsk<'_>, slots: &[SlotSpan]) -> Vec<(usize, BarKey)> {
        let Some(dots) = ask.dots else {
            return Vec::new();
        };
        let horizon = DotHorizon::of(ask.history);
        let floor = floor_ms(ask.history);
        let last_slot = ask.timeline.len().checked_sub(1);
        (slots.iter().enumerate())
            .filter(|(at, slot)| {
                // Of bars sharing an open, the last holds their prints.
                (slots.get(at + 1)).is_none_or(|next| next.start_ms != slot.start_ms)
                    && (horizon.keeps(slot.start_ms)
                        || ask.events && floor.is_none_or(|floor| slot.end_ms > floor))
            })
            .map(|(at, slot)| {
                let end_ms = if Some(slot.index) != last_slot {
                    slot.end_ms
                } else if dots.forming == Some(slot.start_ms) {
                    i64::MAX
                } else {
                    // A slice's last bar holds the print it closed on; the
                    // next one opens the bar after it, if any did.
                    let after_ms = slot.end_ms.saturating_add(1);
                    (ask.history.aggressions_between(after_ms, None))
                        .map(|print| print.timestamp_ms)
                        .find(|at_ms| *at_ms >= after_ms)
                        .unwrap_or(i64::MAX)
                };
                (at, (slot.start_ms, end_ms))
            })
            .collect()
    }

    /// What is left to match of each of `slots`, `[from, to)`, by position.
    pub(super) fn dots_left(
        &mut self,
        ask: &HeatAsk<'_>,
        slots: &[SlotSpan],
    ) -> Vec<Option<(BarKey, i64, i64)>> {
        let mut left = vec![None; slots.len()];
        let Some(dots) = ask.dots else {
            return left;
        };
        self.dots.refresh(ask, dots);
        let spans = Self::dot_spans(ask, slots);
        for (_, span) in &spans {
            self.dots.follow(*span);
        }
        drop_foreign(&mut self.dots.bars, slots);
        let reach = reach_ms(ask.history.config());
        let arrived_ms = arrived_ms(ask);
        for (at, span) in spans {
            let to_ms = arrived_ms.min(span.1.saturating_add(reach));
            let from_ms = match self.dots.bars.get(&span) {
                Some(bar) if bar.done.is_some() => continue,
                Some(bar) => bar.through_ms,
                None => span.0.min(to_ms.saturating_sub(1)),
            };
            left[at] = Some((span, from_ms, to_ms)).filter(|_| from_ms < to_ms);
        }
        left
    }

    /// Match one stretch of the bar over `span`, up to `to_ms`; the runs
    /// that cost as much, and how far it is matched.
    pub(super) fn read_dots(
        &mut self,
        ask: &HeatAsk<'_>,
        span: BarKey,
        to_ms: i64,
    ) -> (usize, i64) {
        let Some(dots) = ask.dots else {
            return (0, i64::MAX);
        };
        let pass = DotPass::new(ask.history, ask.coverage, ask.grouping, dots);
        let context_ms = pass.reach_ms().saturating_mul(CONTEXT_REACHES);
        let read = Reductions {
            blocks: &self.blocks,
            growing: &self.growing,
        };
        let bar = (self.dots.bars.entry(span))
            .or_insert_with(|| Arc::new(BarDots::begin(span, span.0.saturating_sub(context_ms))));
        let from_ms = bar.through_ms;
        let to_ms = to_ms.min(from_ms.max(span.0).saturating_add(STRETCH_MS));
        if to_ms <= from_ms {
            return (0, from_ms);
        }
        let bar = Arc::make_mut(bar);
        let mut passed = 0;
        let prints = bar.read_to(pass, to_ms, 0, |add| {
            read.each(ask, (from_ms, to_ms), &mut |event| {
                passed += 1;
                add(event);
            });
        });
        if to_ms >= span.1.saturating_add(pass.reach_ms()) {
            bar.done = Some(Arc::new(bar.take_dots(pass)));
            bar.tail = Vec::new();
        }
        if span.1 != i64::MAX {
            self.stats.settled_prints_walked += prints as u64;
        }
        (prints + passed / READ_RUNS, to_ms)
    }

    /// The bars of the window, matched as far as their book is read.
    pub(in crate::projection) fn bar_dots(&mut self, ask: &HeatAsk<'_>) -> Vec<Arc<BarDots>> {
        let slots: Vec<SlotSpan> = (ask.timeline)
            .slots_between(ask.start_ms, ask.end_ms.saturating_add(1))
            .collect();
        for (span, mut from_ms, to_ms) in self.dots_left(ask, &slots).into_iter().flatten() {
            let to_ms = match self.growing.cut_ms(span.0) {
                Some(cut_ms) if ask.read == super::BookRead::SoFar => to_ms.min(cut_ms),
                _ => to_ms,
            };
            while from_ms < to_ms {
                from_ms = self.read_dots(ask, span, to_ms).1;
            }
        }
        Self::dot_spans(ask, &slots)
            .into_iter()
            .filter_map(|(_, span)| self.dots.bars.get(&span).cloned())
            .collect()
    }
}

#[cfg(test)]
#[path = "bar_dots_tests.rs"]
pub(crate) mod tests;
