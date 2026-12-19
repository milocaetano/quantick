//! [`FlowRead`]: the versioned, read-only, bounded port over the order-flow
//! facts a [`LiquidityHistory`] keeps.
//!
//! Owner: this crate, which owns the history. Intended consumers: the MCP
//! control surface, indicators, and a later script host behind a neutral script
//! API; each holds `&dyn FlowRead` and reads the same facts the chart is
//! projected from, never the projection itself.
//!
//! Contract:
//! - Every read takes a half-open [`FlowWindow`] `[from_ms, until_ms)` and
//!   visits at most [`MAX_FLOW_ITEMS`] items, oldest first, in a deterministic
//!   order: two identical histories yield identical sequences. A page never
//!   splits one instant, so it may exceed the cap by the items sharing its last
//!   one. A cut page ends [`FlowReadEnd::Truncated`]; reading
//!   `[resume_from_ms, until_ms)` continues it with no item missed or repeated.
//! - Visitors borrow; nothing in the history is cloned, and a visitor that
//!   returns [`ControlFlow::Break`] ends the read at once.
//! - Retention is reported, never hidden: a window reaching before
//!   [`FlowReadMeta::retained_from_ms`] ends [`FlowReadEnd::ClippedByRetention`]
//!   unless it was also truncated; the floor is always readable from
//!   [`FlowRead::meta`].
//! - Bump [`FLOW_READ_VERSION`] when a visited type's fields change meaning or
//!   name.
//!
//! Honesty rules:
//! - A reduction is a fall in displayed depth. Its label is
//!   [`DepthOnly`](interaction::LiquidityEvidence::DepthOnly) or
//!   [`AggressionAligned`](interaction::LiquidityEvidence::AggressionAligned),
//!   never "cancel" or "fill": neither stream identifies the cause. The history
//!   alone produces both labels, since it keeps the prints beside the book:
//!   [`interaction::liquidity_events`] yields `DepthOnly` and
//!   [`interaction::correlate_liquidity`] upgrades a reduction to
//!   `AggressionAligned` when compatible prints (same generation, passive side
//!   and price range) lie within the configured correlation window. Here each
//!   reduction is correlated alone against every compatible print near it, so
//!   its label does not depend on the window or page that read it, and its
//!   `matched_quantity` is compatible quantity nearby, not the chart's exclusive
//!   allocation.
//! - No display setting filters what this port returns: reductions hidden from
//!   the chart, or under its size and fraction floors, are still visited.
//! - Reads past [`FlowReadMeta::complete_through_ms`] are not final: an open run
//!   may still change, a print may still arrive.
//! - A run never bridges a coverage gap: runs never cross a generation, and the
//!   gaps themselves are read through [`FlowRead::gaps`].

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use rust_decimal::Decimal;

use crate::config::DisplayGrouping;
use crate::grouping::{EffectiveGrouping, GroupingWindow, bucket_for_price, sweep_grouped_runs};
use crate::history::{
    Aggression, BboStep, CoverageGap, LiquidityHistory, LiquidityRun, RestingSide,
};
use crate::interaction::{self, AggressionCluster, LiquidityEvent, cluster_aggressions};

/// Version of the [`FlowRead`] contract and the shapes it visits.
pub const FLOW_READ_VERSION: u32 = 1;

/// Most items one read visits before it is truncated.
pub const MAX_FLOW_ITEMS: usize = 4096;

/// A half-open read window `[from_ms, until_ms)` and its item cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowWindow {
    pub from_ms: i64,
    pub until_ms: i64,
    /// Clamped to `1..=MAX_FLOW_ITEMS`.
    pub max_items: usize,
}

impl FlowWindow {
    fn cap(self) -> usize {
        self.max_items.clamp(1, MAX_FLOW_ITEMS)
    }
}

/// What every read of this history shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowReadMeta {
    /// [`FLOW_READ_VERSION`].
    pub version: u32,
    /// The capture's price bucket width; reductions group multiples of it.
    pub base_grouping: Decimal,
    /// The first instant whose book and prints were all recorded and are
    /// still kept; `None` before any stream arrived.
    pub retained_from_ms: Option<i64>,
    /// The instant through which both recorded streams have arrived; facts
    /// after it are not final.
    pub complete_through_ms: Option<i64>,
}

/// How a read ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowReadEnd {
    /// Every item in the window was visited.
    Complete,
    /// The cap was reached; read `[resume_from_ms, until_ms)` for the rest.
    Truncated { resume_from_ms: i64 },
    /// Every kept item was visited, but the window began before
    /// [`FlowReadMeta::retained_from_ms`]: before recording began, or where
    /// retention or a cap has evicted.
    ClippedByRetention { retained_from_ms: i64 },
    /// The visitor returned [`ControlFlow::Break`].
    Stopped,
}

/// A borrowed-item visitor; [`ControlFlow::Break`] stops the read.
pub type Visit<'v, T> = dyn FnMut(&T) -> ControlFlow<()> + 'v;

/// The read-only order-flow port; see the module contract.
pub trait FlowRead {
    fn meta(&self) -> FlowReadMeta;
    /// Resting-book runs per base price bucket intersecting the window,
    /// ordered by end (open runs end at the book's latest instant).
    fn resting(&self, window: FlowWindow, visit: &mut Visit<'_, LiquidityRun>) -> FlowReadEnd;
    /// Aggressive prints timestamped in the window.
    fn prints(&self, window: FlowWindow, visit: &mut Visit<'_, Aggression>) -> FlowReadEnd;
    /// Best bid/ask steps in force anywhere in the window, ordered by end.
    fn bbo_steps(&self, window: FlowWindow, visit: &mut Visit<'_, BboStep>) -> FlowReadEnd;
    /// Displayed-depth reductions timestamped in the window, at `multiple`
    /// base buckets per price range (clamped like a display multiple), each
    /// with its evidence label and no display filter.
    fn reductions(
        &self,
        window: FlowWindow,
        multiple: u32,
        visit: &mut Visit<'_, LiquidityEvent>,
    ) -> FlowReadEnd;
    /// Coverage gaps intersecting the window, ordered by end.
    fn gaps(&self, window: FlowWindow, visit: &mut Visit<'_, CoverageGap>) -> FlowReadEnd;
}

impl FlowRead for LiquidityHistory {
    fn meta(&self) -> FlowReadMeta {
        let retained_from_ms = [
            self.recorded_from_ms(),
            self.retention_start_ms(),
            self.book_eviction()
                .map(|eviction| eviction.retained_from_ms),
            self.runs_evicted_through_ms(),
            self.evicted_through_ms().map(|ms| ms.saturating_add(1)),
        ]
        .into_iter()
        .flatten()
        .max();
        let complete_through_ms = match (self.latest_book_ms(), self.latest_print_ms()) {
            (Some(book), Some(print)) => Some(book.min(print)),
            (book, print) => book.or(print),
        };
        FlowReadMeta {
            version: FLOW_READ_VERSION,
            base_grouping: self.config().price_grouping,
            retained_from_ms,
            complete_through_ms,
        }
    }

    fn resting(&self, window: FlowWindow, visit: &mut Visit<'_, LiquidityRun>) -> FlowReadEnd {
        let read = match Read::new(self, window) {
            Ok(read) => read,
            Err(end) => return end,
        };
        // The same effective end `runs_intersecting` tests, so a resumed read
        // admits exactly the runs this one did not visit.
        let latest = self.latest_book_ms().unwrap_or(window.until_ms);
        let mut items: Vec<_> = self
            .runs_intersecting(read.from_ms, window.until_ms)
            .map(|run| (run.end_ms.unwrap_or(latest).min(window.until_ms), run))
            .collect();
        items.sort_by(|(a_key, a), (b_key, b)| {
            (
                a_key,
                a.start_ms,
                a.generation,
                side_rank(a.side),
                a.price_bucket,
            )
                .cmp(&(
                    b_key,
                    b.start_ms,
                    b.generation,
                    side_rank(b.side),
                    b.price_bucket,
                ))
        });
        read.finish(page(&items, window.cap(), visit), Resume::Interval)
    }

    fn prints(&self, window: FlowWindow, visit: &mut Visit<'_, Aggression>) -> FlowReadEnd {
        let read = match Read::new(self, window) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let mut items: Vec<_> = self
            .aggressions_since(read.from_ms)
            .filter(|print| (read.from_ms..window.until_ms).contains(&print.timestamp_ms))
            .map(|print| (print.timestamp_ms, print))
            .collect();
        items.sort_by_key(|(at, print)| (*at, print.agg_id));
        read.finish(page(&items, window.cap(), visit), Resume::Point)
    }

    fn bbo_steps(&self, window: FlowWindow, visit: &mut Visit<'_, BboStep>) -> FlowReadEnd {
        let read = match Read::new(self, window) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let steps: Vec<&BboStep> = self
            .bbo()
            .steps_between(read.from_ms, window.until_ms)
            .collect();
        // A step ends where the next begins; the last is clamped to the window.
        let items: Vec<_> = steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let end = steps
                    .get(index + 1)
                    .map_or(window.until_ms, |next| next.start_ms);
                (end.min(window.until_ms), *step)
            })
            .collect();
        read.finish(page(&items, window.cap(), visit), Resume::Interval)
    }

    fn reductions(
        &self,
        window: FlowWindow,
        multiple: u32,
        visit: &mut Visit<'_, LiquidityEvent>,
    ) -> FlowReadEnd {
        let read = match Read::new(self, window) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let events = reductions_in(self, read.from_ms, window.until_ms, multiple);
        let items: Vec<_> = events
            .iter()
            .map(|event| (event.timestamp_ms, event))
            .collect();
        read.finish(page(&items, window.cap(), visit), Resume::Point)
    }

    fn gaps(&self, window: FlowWindow, visit: &mut Visit<'_, CoverageGap>) -> FlowReadEnd {
        let read = match Read::new(self, window) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let mut items: Vec<_> = self
            .coverage_gaps()
            .filter(|gap| {
                gap.start_ms < window.until_ms && gap.end_ms.is_none_or(|end| end > read.from_ms)
            })
            .map(|gap| (gap.end_ms.unwrap_or(i64::MAX).min(window.until_ms), gap))
            .collect();
        items.sort_by_key(|(key, gap)| (*key, gap.start_ms));
        read.finish(page(&items, window.cap(), visit), Resume::Interval)
    }
}

/// One read's window after the retention floor.
struct Read {
    from_ms: i64,
    clipped_at: Option<i64>,
}

impl Read {
    /// The read's end at once when nothing kept can intersect the window:
    /// clipped when retention emptied it, so a wholly evicted window is
    /// never reported complete.
    fn new(history: &LiquidityHistory, window: FlowWindow) -> Result<Self, FlowReadEnd> {
        let floor = history.meta().retained_from_ms;
        let clipped_at = floor.filter(|floor| *floor > window.from_ms);
        let from_ms = clipped_at.unwrap_or(window.from_ms);
        if from_ms < window.until_ms {
            Ok(Self {
                from_ms,
                clipped_at,
            })
        } else {
            Err(Self {
                from_ms,
                clipped_at,
            }
            .finish(Paged::Done, Resume::Point))
        }
    }

    fn finish(self, paged: Paged, resume: Resume) -> FlowReadEnd {
        match paged {
            Paged::Stopped => FlowReadEnd::Stopped,
            // An interval ending at the cut cannot intersect `[cut, ..)`; a
            // point at the cut can, so a point read resumes one past it.
            Paged::Cut(last_key) => FlowReadEnd::Truncated {
                resume_from_ms: match resume {
                    Resume::Interval => last_key,
                    Resume::Point => last_key.saturating_add(1),
                },
            },
            Paged::Done => self
                .clipped_at
                .map_or(FlowReadEnd::Complete, |retained_from_ms| {
                    FlowReadEnd::ClippedByRetention { retained_from_ms }
                }),
        }
    }
}

#[derive(Clone, Copy)]
enum Resume {
    /// Keyed by end: a resumed read admits what ends after the cut.
    Interval,
    /// Keyed by instant: a resumed read admits what lies after the cut.
    Point,
}

enum Paged {
    Done,
    /// Stopped after every item keyed at or before this instant.
    Cut(i64),
    Stopped,
}

/// Visit `items`, sorted by key, until `cap` is reached at an instant boundary.
fn page<T>(items: &[(i64, &T)], cap: usize, visit: &mut Visit<'_, T>) -> Paged {
    let mut last_key = None;
    for (visited, (key, item)) in items.iter().enumerate() {
        if visited >= cap
            && let Some(last) = last_key
            && *key != last
        {
            return Paged::Cut(last);
        }
        if visit(item).is_break() {
            return Paged::Stopped;
        }
        last_key = Some(*key);
    }
    Paged::Done
}

/// Every reduction timestamped in `[from_ms, until_ms)`, labelled, unfiltered.
fn reductions_in(
    history: &LiquidityHistory,
    from_ms: i64,
    until_ms: i64,
    multiple: u32,
) -> Vec<LiquidityEvent> {
    let base = history.config().price_grouping;
    let grouping =
        EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), base, Decimal::ZERO);
    // The sweep reports a change only after its window's start, and only
    // where the runs before it are kept: start one instant early, never
    // before the retention floor.
    let sweep_from = from_ms
        .saturating_sub(1)
        .max(history.retention_start_ms().unwrap_or(i64::MIN));
    let mut prices = history
        .runs_intersecting(sweep_from, until_ms)
        .map(|run| run.price_bucket);
    let Some(first) = prices.next() else {
        return Vec::new();
    };
    let (low, high) = prices.fold((first, first), |(low, high), price| {
        (low.min(price), high.max(price))
    });
    let coverage: Vec<_> = history.coverage_segments().cloned().collect();
    let grouped = sweep_grouped_runs(
        history.runs_intersecting(sweep_from, until_ms),
        coverage.iter(),
        grouping,
        GroupingWindow {
            start_ms: sweep_from,
            end_ms: until_ms,
            open_run_end_ms: history.latest_book_ms().unwrap_or(until_ms),
            price_low: bucket_for_price(low, grouping),
            price_high: bucket_for_price(high, grouping) + grouping.bucket_width,
        },
    );
    let mut events = interaction::liquidity_events(&grouped.transitions);
    events.retain(|event| event.timestamp_ms >= from_ms);
    let Some((first_ms, last_ms)) = events
        .first()
        .zip(events.last())
        .map(|(first, last)| (first.timestamp_ms, last.timestamp_ms))
    else {
        return events;
    };

    // Raw clusters (one per print), so what lies near a reduction does not
    // depend on where the window cut the tape.
    let reach = history.config().liquidity_correlation_ms.max(0);
    let near_from = first_ms.saturating_sub(reach);
    let near_until = last_ms.saturating_add(reach);
    let prints = history
        .aggressions_since(near_from)
        .filter(|print| print.timestamp_ms <= near_until);
    let mut compatible: BTreeMap<(u64, u8, Decimal), Vec<AggressionCluster>> = BTreeMap::new();
    for cluster in cluster_aggressions(prints, &coverage, grouping, 0) {
        if let Some(generation) = cluster.generation {
            compatible
                .entry((
                    generation,
                    side_rank(cluster.consumed_side),
                    cluster.price_bucket,
                ))
                .or_default()
                .push(cluster);
        }
    }
    for event in &mut events {
        let key = (event.generation, side_rank(event.side), event.price_bucket);
        if let Some(clusters) = compatible.get_mut(&key) {
            // Alone: `correlate_liquidity` resets the clusters' allocation on
            // every call, so no reduction's label hangs on another's.
            interaction::correlate_liquidity(std::slice::from_mut(event), clusters, reach);
        }
    }
    events
}

fn side_rank(side: RestingSide) -> u8 {
    match side {
        RestingSide::Bid => 0,
        RestingSide::Ask => 1,
    }
}

#[cfg(test)]
#[path = "flow_read_tests.rs"]
mod flow_read_tests;
