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
//!   visits at most its `max_items` (never over [`MAX_FLOW_ITEMS`]) items,
//!   oldest first, in a deterministic order: two identical histories yield
//!   identical sequences. A cut page ends [`FlowReadEnd::Truncated`], which may
//!   fall inside one instant; reading `[resume_from_ms, until_ms)` with its
//!   `skip` continues it with no item missed or repeated.
//! - A cursor `(resume_from_ms, skip)` assumes the history did not change
//!   between pages. If it did, the resumed read still visits a bounded page of
//!   the history as it now stands, in order from the cursor, but items near
//!   the cursor may be missed or repeated: `skip` counts what the cursor's
//!   instant held when it was cut, a print delivered late can land before or
//!   at the cursor, and an open run's key moves with the book. A reduction
//!   within the correlation window of [`FlowReadMeta::complete_through_ms`]
//!   may still be relabelled by such a print. When retention has passed the
//!   cursor, the read starts at the floor with `skip` reset to 0 and ends
//!   [`FlowReadEnd::ClippedByRetention`] unless truncated again.
//! - Sorting scales with the page, not the window: runs and BBO steps are
//!   read lazily in key order, prints select the page before sorting, and a
//!   reduction probe sorts its span's reductions. Linear passes remain:
//!   finding prints and runs filters what is kept after the cursor (a late
//!   print can sit anywhere; a run is checked against the window's end by
//!   start); gaps filter every kept gap and sort those in the window, which
//!   are few; a reductions page lists the window's runs once, and each probe
//!   of its doubling span filters that list and reads every coverage segment;
//!   and labelling the page filters, once, every print kept after its first
//!   reduction less the correlation window.
//! - Visitors borrow; nothing in the history is cloned, and a visitor that
//!   returns [`ControlFlow::Break`] ends the read at once.
//! - Retention is reported, never hidden: a window reaching before
//!   [`FlowReadMeta::retained_from_ms`] ends [`FlowReadEnd::ClippedByRetention`]
//!   unless it was also truncated; the floor is always readable from
//!   [`FlowRead::meta`] and is inclusive. A reduction compares the depth before
//!   its instant with the depth at it, so one exactly at the floor is visited
//!   when that earlier depth is kept; where retention or a cap evicted it, the
//!   reductions' floor,
//!   [`FlowReadMeta::reductions_from_ms`], is later, and a reductions read
//!   reaching before it is clipped there, never complete.
//! - Bump [`FLOW_READ_VERSION`] when a visited type's fields change meaning or
//!   name; its doc lists what each version changed.
//!
//! Honesty rules:
//! - Depth is exact to [`FlowReadMeta::depth_precision`], never finer: a base
//!   bucket's run keeps its opening quantity until the live total moves past
//!   that fraction of the larger of the two. An update whose bucket stays
//!   inside it is not visited; a slow decline is visited once, at the instant
//!   it adds up past it. `before`, `after` and a run's quantity may each be
//!   that far from the live total, so `removed`, their difference, can carry
//!   the whole of `before`'s drift, and a range of several buckets can show a
//!   fall while its live total rose. Updates sharing one millisecond fold into
//!   one observation: a fall a rise undid within it is not seen. The BBO steps
//!   are exact.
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
//! - Prints the history was told it did not record are a print gap, read
//!   through [`FlowRead::print_gaps`]: no print there is not no trade.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::ops::ControlFlow;

use rust_decimal::Decimal;

use crate::capture::{CaptureSettings, DisplayGrouping};
use crate::grouping::{
    EffectiveGrouping, GroupingWindow, bucket_for_price, side_key, sweep_grouped_runs,
};
use crate::history::{
    Aggression, BboStep, ClosedRuns, CoverageGap, DEPTH_PRECISION, LiquidityHistory, LiquidityRun,
    PrintGap,
};
use crate::interaction::{self, AggressionCluster, LiquidityEvent, cluster_aggressions};

/// Version of the [`FlowRead`] contract and the shapes it visits.
///
/// 5: the meta adds [`FlowReadMeta::book_recorded_from_ms`] and
/// [`FlowReadMeta::correlation_ms`], [`FlowRead::print_gaps`] reads where
/// prints were not recorded, and [`FlowReadMeta::complete_through_ms`]
/// follows the book alone while print recording is stopped.
///
/// 4: reductions come from the liquidity runs, as [`FlowRead::resting`] does,
/// so an update that keeps its bucket within [`FlowReadMeta::depth_precision`]
/// is no longer visited and `before` and `after` are exact only to it; in 3
/// they were the exact book.
pub const FLOW_READ_VERSION: u32 = 5;

/// Most items one read visits before it is truncated.
pub const MAX_FLOW_ITEMS: usize = 4096;

/// A half-open read window `[from_ms, until_ms)` and its item cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowWindow {
    pub from_ms: i64,
    pub until_ms: i64,
    /// Clamped to `1..=MAX_FLOW_ITEMS`.
    pub max_items: usize,
    /// Items passed over at the window's start before any is visited: the
    /// `skip` of the [`FlowReadEnd::Truncated`] this read resumes, else 0.
    pub skip: usize,
}

impl FlowWindow {
    fn cap(self) -> usize {
        self.max_items.clamp(1, MAX_FLOW_ITEMS)
    }

    /// Items a page pulls: those it skips and visits, and one more to tell a
    /// cut page from a complete one.
    fn needed(self) -> usize {
        self.skip.saturating_add(self.cap()).saturating_add(1)
    }
}

/// The first span a reduction read sweeps; it doubles until it holds a page.
const FIRST_REDUCTION_SPAN_MS: i64 = 64;

/// What every read of this history shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowReadMeta {
    /// [`FLOW_READ_VERSION`].
    pub version: u32,
    /// The capture's price bucket width; reductions group multiples of it.
    pub base_grouping: Decimal,
    /// [`DEPTH_PRECISION`]: how far a resting quantity or a reduction's
    /// totals may be from the live book, as a fraction of the larger.
    pub depth_precision: Decimal,
    /// The first instant any stream was recorded whose record is still
    /// kept, from the earliest event of either stream, so it never hangs on
    /// arrival order; `None` before any stream arrived. The book may begin later:
    /// see [`Self::book_recorded_from_ms`].
    pub retained_from_ms: Option<i64>,
    /// The first instant whose reductions are all known, inclusive: at or
    /// after [`Self::retained_from_ms`], later where retention or a cap
    /// evicted the depth just before an instant. A reductions read reaching
    /// before it ends [`FlowReadEnd::ClippedByRetention`] at it.
    pub reductions_from_ms: Option<i64>,
    /// The instant through which both recorded streams have arrived; facts
    /// after it are not final. While print recording is stopped the tape
    /// cannot arrive, so it follows the book alone; once recording resumed,
    /// the tape counts as arrived through the gap's end.
    pub complete_through_ms: Option<i64>,
    /// Where the first recorded book began, kept when retention or a cap
    /// evicts it: before it nothing was recorded, after it and before
    /// [`Self::retained_from_ms`] the book was recorded and is gone. `None`
    /// before any book.
    pub book_recorded_from_ms: Option<i64>,
    /// The capture's correlation window: a print this close to a reduction
    /// may relabel it, so facts within it of
    /// [`Self::complete_through_ms`] may still change.
    pub correlation_ms: i64,
}

/// How a read ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowReadEnd {
    /// Every item in the window was visited.
    Complete,
    /// The cap was reached; read `[resume_from_ms, until_ms)` with this
    /// `skip` for the rest.
    Truncated { resume_from_ms: i64, skip: usize },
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
    /// Print gaps (where prints were not recorded) intersecting the window,
    /// ordered by end.
    fn print_gaps(&self, window: FlowWindow, visit: &mut Visit<'_, PrintGap>) -> FlowReadEnd;
}

impl<C: CaptureSettings> FlowRead for LiquidityHistory<C> {
    fn meta(&self) -> FlowReadMeta {
        let retained_from_ms = retained_from(self);
        let complete_through_ms = match (self.latest_book_ms(), print_clock(self)) {
            (Some(book), Some(print)) => Some(book.min(print)),
            (book, print) => book.or(print),
        };
        FlowReadMeta {
            version: FLOW_READ_VERSION,
            base_grouping: self.capture().price_grouping,
            depth_precision: DEPTH_PRECISION,
            retained_from_ms,
            reductions_from_ms: reduction_floor(self, retained_from_ms),
            complete_through_ms,
            book_recorded_from_ms: self
                .book_eviction()
                .map(|eviction| eviction.captured_from_ms)
                .or_else(|| {
                    self.coverage_segments()
                        .next()
                        .map(|segment| segment.start_ms)
                }),
            correlation_ms: self.capture().liquidity_correlation_ms,
        }
    }

    fn resting(&self, window: FlowWindow, visit: &mut Visit<'_, LiquidityRun>) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().retained_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let items = resting_items(self, read.window.from_ms, window.until_ms);
        read.finish(page(items, read.window, visit), Resume::Interval)
    }

    fn prints(&self, window: FlowWindow, visit: &mut Visit<'_, Aggression>) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().retained_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let mut items: Vec<_> = self
            .aggressions_since(read.window.from_ms)
            .filter(|print| (read.window.from_ms..window.until_ms).contains(&print.timestamp_ms))
            .map(|print| (print.timestamp_ms, print))
            .collect();
        // A total order, so selecting the page first cannot reorder ties.
        let order = |(at, print): &(i64, &Aggression)| {
            (
                *at,
                print.agg_id,
                print.generation,
                print.price,
                print.quantity,
                print.side == quantick_engine::Side::Sell,
            )
        };
        let needed = read.window.needed();
        if items.len() > needed {
            items.select_nth_unstable_by_key(needed - 1, order);
            items.truncate(needed);
        }
        items.sort_by_key(order);
        read.finish(page(items, read.window, visit), Resume::Point)
    }

    fn bbo_steps(&self, window: FlowWindow, visit: &mut Visit<'_, BboStep>) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().retained_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let mut steps = self
            .bbo()
            .steps_between(read.window.from_ms, window.until_ms)
            .peekable();
        // A step ends where the next begins; the last is clamped to the window.
        let items = std::iter::from_fn(move || {
            let step = steps.next()?;
            let end = steps.peek().map_or(window.until_ms, |next| next.start_ms);
            Some((end.min(window.until_ms), step))
        });
        read.finish(page(items, read.window, visit), Resume::Interval)
    }

    fn reductions(
        &self,
        window: FlowWindow,
        multiple: u32,
        visit: &mut Visit<'_, LiquidityEvent>,
    ) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().reductions_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let base = self.capture().price_grouping;
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), base, Decimal::ZERO);
        // The sweep reports a change only after its window's start: start one
        // instant early. `from_ms` is past `reduction_floor`, so the depth
        // before it is kept.
        let sweep_from = read.window.from_ms.saturating_sub(1);
        // Walked once a page: a walk passes every run that ended after the
        // window too.
        // Held packed: a script may ask for millions of runs.
        let mut runs = ClosedRuns::default();
        for run in walk(self.runs_intersecting(sweep_from, window.until_ms)) {
            runs.push_back(run);
        }
        // Few enough runs are swept at once. Else sweep a span doubling from
        // the cursor until it holds the page, so the sweep scales with the
        // page, not the window.
        let needed = read.window.needed();
        let mut span = if runs.len() <= needed.saturating_mul(4) {
            i64::MAX
        } else {
            FIRST_REDUCTION_SPAN_MS
        };
        let mut events = loop {
            let until_ms = match span {
                // The whole window, though it starts before the epoch.
                i64::MAX => window.until_ms,
                _ => (read.window.from_ms.saturating_add(span)).min(window.until_ms),
            };
            let events = reductions_in(self, &runs, sweep_from, until_ms, grouping);
            if events.len() >= needed || until_ms == window.until_ms {
                break events;
            }
            span = span.saturating_mul(2);
        };
        events.truncate(needed);
        label_reductions(self, &mut events, grouping);
        let items = events.iter().map(|event| (event.timestamp_ms, event));
        read.finish(page(items, read.window, visit), Resume::Point)
    }

    fn gaps(&self, window: FlowWindow, visit: &mut Visit<'_, CoverageGap>) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().retained_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        let mut items: Vec<_> = self
            .coverage_gaps()
            .filter(|gap| {
                gap.start_ms < window.until_ms
                    && gap.end_ms.is_none_or(|end| end > read.window.from_ms)
            })
            .map(|gap| (gap.end_ms.unwrap_or(i64::MAX).min(window.until_ms), gap))
            .collect();
        items.sort_by_key(|(key, gap)| (*key, gap.start_ms));
        read.finish(page(items, read.window, visit), Resume::Interval)
    }

    fn print_gaps(&self, window: FlowWindow, visit: &mut Visit<'_, PrintGap>) -> FlowReadEnd {
        let read = match Read::new(window, self.meta().retained_from_ms) {
            Ok(read) => read,
            Err(end) => return end,
        };
        // Kept in start order, never overlapping: their ends are in order too.
        let items = self
            .print_coverage_gaps()
            .filter(|gap| {
                gap.start_ms < window.until_ms
                    && gap.end_ms.is_none_or(|end| end > read.window.from_ms)
            })
            .map(|gap| (gap.end_ms.unwrap_or(i64::MAX).min(window.until_ms), gap));
        read.finish(page(items, read.window, visit), Resume::Interval)
    }
}

/// How far the tape is known: the newest print, or through a closed print
/// gap; `None` while recording is stopped, so the book alone decides.
fn print_clock<C: CaptureSettings>(history: &LiquidityHistory<C>) -> Option<i64> {
    let gap_end = match history.print_coverage_gaps().last() {
        Some(gap) => Some(gap.end_ms?.saturating_sub(1)),
        None => None,
    };
    history.latest_print_ms().max(gap_end)
}

/// One read's window after the retention floor.
#[derive(Clone, Copy)]
struct Read {
    window: FlowWindow,
    clipped_at: Option<i64>,
}

impl Read {
    /// The read's end at once when nothing kept can intersect the window:
    /// clipped when retention emptied it, so a wholly evicted window is
    /// never reported complete.
    fn new(window: FlowWindow, floor: Option<i64>) -> Result<Self, FlowReadEnd> {
        let clipped_at = floor.filter(|floor| *floor > window.from_ms);
        // A clipped window starts at the floor, so `skip` resets: it counted
        // items of the evicted cursor instant, not of the floor's.
        let window = clipped_at.map_or(window, |floor| FlowWindow {
            from_ms: floor,
            skip: 0,
            ..window
        });
        let read = Self { window, clipped_at };
        if window.from_ms < window.until_ms {
            Ok(read)
        } else {
            Err(read.finish(Paged::Done, Resume::Point))
        }
    }

    fn finish(self, paged: Paged, resume: Resume) -> FlowReadEnd {
        match paged {
            Paged::Stopped => FlowReadEnd::Stopped,
            // An interval keyed `k` intersects `[k - 1, ..)` but not `[k, ..)`;
            // a point at `k` lies in `[k, ..)` but not `[k + 1, ..)`. A cut
            // inside an instant resumes where that instant leads the window
            // and skips the items of it already visited.
            Paged::Cut {
                last_key,
                at_last_key,
                next_key,
            } => {
                let (resume_from_ms, skip) = match (resume, next_key == last_key) {
                    (Resume::Interval, false) => (last_key, 0),
                    (Resume::Point, false) => (last_key.saturating_add(1), 0),
                    (Resume::Interval, true) => (last_key.saturating_sub(1), at_last_key),
                    (Resume::Point, true) => (last_key, at_last_key),
                };
                FlowReadEnd::Truncated {
                    resume_from_ms,
                    skip,
                }
            }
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
    /// The cap was reached with `next_key` still to visit.
    Cut {
        last_key: i64,
        /// Items keyed `last_key` this read passed over or visited.
        at_last_key: usize,
        next_key: i64,
    },
    Stopped,
}

/// Visit `items`, in key order, after passing over `window.skip` of them,
/// until the cap is reached; it pulls at most `window.needed()` of them.
fn page<T>(
    items: impl IntoIterator<Item = (i64, impl Borrow<T>)>,
    window: FlowWindow,
    visit: &mut Visit<'_, T>,
) -> Paged {
    let (mut visited, mut last_key, mut at_last_key) = (0, None, 0);
    for (index, (key, item)) in items.into_iter().enumerate() {
        if let Some(last_key) = last_key
            && visited == window.cap()
        {
            return Paged::Cut {
                last_key,
                at_last_key,
                next_key: key,
            };
        }
        if last_key == Some(key) {
            at_last_key += 1;
        } else {
            (last_key, at_last_key) = (Some(key), 1);
        }
        if index < window.skip {
            continue;
        }
        if visit(item.borrow()).is_break() {
            return Paged::Stopped;
        }
        visited += 1;
    }
    Paged::Done
}

/// The runs intersecting `[from_ms, until_ms)`, keyed by their end clamped
/// to the window, lazily in key order: closed runs are kept in end order and
/// open runs end at the book's latest instant, after every closed one.
fn resting_items<C: CaptureSettings>(
    history: &LiquidityHistory<C>,
    from_ms: i64,
    until_ms: i64,
) -> impl Iterator<Item = (i64, LiquidityRun)> {
    // The same effective end `runs_intersecting` tests, so a resumed read
    // admits exactly the runs this one did not visit.
    let latest = history.latest_book_ms().unwrap_or(until_ms);
    history
        .runs_intersecting(from_ms, until_ms)
        .map(move |run| (run.end_ms.unwrap_or(latest).min(until_ms), run))
}

/// [`FlowReadMeta::retained_from_ms`].
fn retained_from<C: CaptureSettings>(history: &LiquidityHistory<C>) -> Option<i64> {
    [
        history.earliest_recorded_ms(),
        history.retention_start_ms(),
        history
            .book_eviction()
            .map(|eviction| eviction.retained_from_ms),
        history.runs_evicted_through_ms(),
        history.evicted_through_ms().map(|ms| ms.saturating_add(1)),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// [`FlowReadMeta::reductions_from_ms`]: after `retained_from_ms`, and after
/// the last instant whose earlier depth retention or a cap evicted.
fn reduction_floor<C: CaptureSettings>(
    history: &LiquidityHistory<C>,
    retained_from_ms: Option<i64>,
) -> Option<i64> {
    let depth_evicted_at = [
        history.retention_start_ms(),
        history
            .book_eviction()
            .map(|eviction| eviction.retained_from_ms),
        history.runs_evicted_through_ms(),
    ]
    .into_iter()
    .flatten()
    .max();
    retained_from_ms.max(depth_evicted_at.map(|ms| ms.saturating_add(1)))
}

/// `items` of one walk over the history; tests count the walks.
fn walk<I>(items: I) -> I {
    #[cfg(test)]
    flow_read_tests::WALKS.with(|walks| walks.set(walks.get() + 1));
    items
}

/// Every reduction of `runs` timestamped in `(sweep_from, until_ms)`,
/// unfiltered, before [`label_reductions`].
fn reductions_in<C: CaptureSettings>(
    history: &LiquidityHistory<C>,
    runs: &ClosedRuns,
    sweep_from: i64,
    until_ms: i64,
    grouping: EffectiveGrouping,
) -> Vec<LiquidityEvent> {
    // Filtered twice rather than collected: a held book is millions of runs.
    let swept = || runs.since(0).filter(|run| run.start_ms < until_ms);
    let mut prices = swept().map(|run| run.price_bucket);
    let Some(first) = prices.next() else {
        return Vec::new();
    };
    let (low, high) = prices.fold((first, first), |(low, high), price| {
        (low.min(price), high.max(price))
    });
    let grouped = sweep_grouped_runs(
        swept(),
        history.coverage_segments(),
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
    events.retain(|event| event.timestamp_ms > sweep_from && event.timestamp_ms < until_ms);
    events.sort_by_key(|event| (event.timestamp_ms, event.event_id));
    events
}

/// Label `events`, in time order, against the prints near them.
fn label_reductions<C: CaptureSettings>(
    history: &LiquidityHistory<C>,
    events: &mut [LiquidityEvent],
    grouping: EffectiveGrouping,
) {
    let Some((first_ms, last_ms)) = events
        .first()
        .zip(events.last())
        .map(|(first, last)| (first.timestamp_ms, last.timestamp_ms))
    else {
        return;
    };

    // Raw clusters (one per print), so what lies near a reduction does not
    // depend on where the window cut the tape.
    let reach = history.capture().liquidity_correlation_ms.max(0);
    let near_from = first_ms.saturating_sub(reach);
    let near_until = last_ms.saturating_add(reach);
    let prints =
        walk(history.aggressions_since(near_from)).filter(|print| print.timestamp_ms <= near_until);
    let coverage: Vec<_> = history.coverage_segments().cloned().collect();
    let mut compatible: BTreeMap<(u64, u8, Decimal), Vec<AggressionCluster>> = BTreeMap::new();
    for cluster in cluster_aggressions(prints, &coverage, grouping, 0) {
        if let Some(generation) = cluster.generation {
            compatible
                .entry((
                    generation,
                    side_key(cluster.consumed_side),
                    cluster.price_bucket,
                ))
                .or_default()
                .push(cluster);
        }
    }
    for event in events {
        let key = (event.generation, side_key(event.side), event.price_bucket);
        if let Some(clusters) = compatible.get_mut(&key) {
            // One print each, in time order: read only those within reach.
            let near = |ms: i64| clusters.partition_point(|print| print.timestamp_ms < ms);
            let near = near(event.timestamp_ms.saturating_sub(reach))
                ..near(event.timestamp_ms.saturating_add(reach).saturating_add(1));
            // Alone: `correlate_liquidity` resets the clusters' allocation on
            // every call, so no reduction's label hangs on another's.
            let clusters = &mut clusters[near];
            #[cfg(test)]
            flow_read_tests::COMPARED.with(|prints| prints.set(prints.get() + clusters.len()));
            interaction::correlate_liquidity(std::slice::from_mut(event), clusters, reach);
        }
    }
}

#[cfg(test)]
#[path = "flow_read_tests.rs"]
mod flow_read_tests;
