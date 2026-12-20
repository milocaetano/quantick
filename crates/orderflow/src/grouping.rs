//! Deterministic renderer-only grouping of captured liquidity runs.
//!
//! Capture always remains in `CaptureConfig::price_grouping` base buckets.
//! This module performs a projection-time sweep into wider visual ranges, so
//! changing zoom or display grouping never resets honest retained history.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::capture::{DisplayGrouping, MAX_DISPLAY_GROUP_MULTIPLE};
use super::history::{CoverageSegment, LiquidityRun, RestingSide};

/// Resolved visual grouping for one projection frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveGrouping {
    /// Exact capture/RLE bucket width.
    pub base_width: Decimal,
    /// Exact number of adjacent base buckets in one visual range.
    pub multiple: u32,
    /// Exact visual range width (`base_width * multiple`).
    pub bucket_width: Decimal,
}

impl EffectiveGrouping {
    /// Resolve display settings against the visible price span.
    ///
    /// The result is always an integer multiple of the positive base width.
    #[must_use]
    pub fn resolve(display: DisplayGrouping, base_width: Decimal, visible_span: Decimal) -> Self {
        let base_width = if base_width > Decimal::ZERO {
            base_width
        } else {
            Decimal::ONE
        };
        let requested = match display {
            DisplayGrouping::Native => 1,
            DisplayGrouping::Multiple(multiple) => multiple.clamp(1, MAX_DISPLAY_GROUP_MULTIPLE),
            DisplayGrouping::Adaptive { target_rows } => {
                adaptive_multiple(base_width, visible_span, target_rows)
            }
        };
        from_multiple(base_width, requested)
    }
}

fn from_multiple(base_width: Decimal, multiple: u32) -> EffectiveGrouping {
    let multiple = multiple.max(1);
    let Some(bucket_width) = base_width.checked_mul(Decimal::from(multiple)) else {
        return EffectiveGrouping {
            base_width,
            multiple: 1,
            bucket_width: base_width,
        };
    };
    EffectiveGrouping {
        base_width,
        multiple,
        bucket_width,
    }
}

fn adaptive_multiple(base_width: Decimal, visible_span: Decimal, target_rows: u32) -> u32 {
    if visible_span <= Decimal::ZERO {
        return 1;
    }
    let target_rows = target_rows.max(1);
    let requested = visible_span / base_width / Decimal::from(target_rows);
    let whole = requested.trunc();
    let ceiling = if requested > whole {
        whole + Decimal::ONE
    } else {
        whole
    };
    ceiling
        .to_u32()
        .unwrap_or(MAX_DISPLAY_GROUP_MULTIPLE)
        .clamp(1, MAX_DISPLAY_GROUP_MULTIPLE)
}

/// Exact bounds used by the grouping sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupingWindow {
    /// Inclusive visible/retained time floor.
    pub start_ms: i64,
    /// Exclusive visual timeline end.
    pub end_ms: i64,
    /// Latest timestamp for which book state is known.
    pub open_run_end_ms: i64,
    pub price_low: Decimal,
    pub price_high: Decimal,
}

/// One constant summed-quantity interval in a visual price range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualLiquidityRun {
    /// Synchronization generation. Visual runs never bridge generations.
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Sum of all captured base buckets in this visual range.
    pub quantity: Decimal,
    /// The largest single base bucket among them: what a heat scale measured
    /// on single levels reads, so a wall in a wide range is not averaged away.
    pub peak: Decimal,
    /// Inclusive observation timestamp.
    pub start_ms: i64,
    /// Exclusive change timestamp.
    pub end_ms: i64,
    /// When the range last changed: `start_ms`, or earlier for a run the
    /// window's start clips, as far back as the supplied base runs show. A
    /// range of several base buckets is dated by its largest one's run
    /// run, the one it is coloured by.
    /// What a band's colour is dated by
    /// ([`LiquidityHistory::heat_scale_at`](crate::history::LiquidityHistory::heat_scale_at)),
    /// so a moving window cannot recolour a level that only rested.
    pub since_ms: i64,
}

/// One factual change between two visual-range quantities.
///
/// Window clipping, retention clipping, snapshot starts, coverage ends, gap
/// boundaries and levels that left a sliding depth view
/// ([`LiquidityRun::left_view`]) are excluded. Consumers may therefore turn reductions into
/// neutral "displayed liquidity decreased" events without inventing causes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiquidityTransition {
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Exchange timestamp at which the new total became observable.
    pub timestamp_ms: i64,
    /// Opening quantity of the run held before the observation, not the live total:
    /// runs are otherwise cut only when a bucket moves more than 10% (a level appearing, vanishing or leaving the view also cuts), so this can lag by that band.
    pub before: Decimal,
    /// Summed displayed quantity immediately after the observation.
    pub after: Decimal,
}

/// Complete output of one grouping sweep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupedLiquidity {
    /// Constant visual-range intervals.
    pub runs: Vec<VisualLiquidityRun>,
    /// Honest, interior before/after observations.
    pub transitions: Vec<LiquidityTransition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    generation: u64,
    side: u8,
    price_bucket: Decimal,
}

impl GroupKey {
    fn new(generation: u64, side: RestingSide, price_bucket: Decimal) -> Self {
        Self {
            generation,
            side: side_key(side),
            price_bucket,
        }
    }

    fn public_side(self) -> RestingSide {
        if self.side == 0 {
            quantick_orderbook::BookSide::Bid
        } else {
            quantick_orderbook::BookSide::Ask
        }
    }
}

#[derive(Debug, Default)]
struct Change {
    starts: Decimal,
    ends: Decimal,
    /// Quantity whose observation ended here: it stops being drawn, and
    /// nothing is said about where it went.
    left_view: Decimal,
    observed: bool,
}

/// One visual range's changes, and each base bucket's size that begins
/// (`true`) or stops there at an instant; the sizes only when a range holds
/// more than one base bucket, since one bucket's peak is its quantity.
#[derive(Debug, Default)]
struct Group {
    changes: BTreeMap<i64, Change>,
    /// The latest start among the base runs that began before the window.
    began_before_ms: Option<i64>,
    /// `(at, begins, size, the run's start)`.
    sizes: Vec<(i64, bool, Decimal, i64)>,
    /// Where a resumed sweep found this range ([`SweepCut`]); `None` sweeps
    /// it from the window's start.
    resumed: Option<Standing>,
}

/// One visual range as a sweep left it before a change: what a sweep
/// resumed there starts from.
#[derive(Debug, Clone)]
struct Standing {
    quantity: Decimal,
    peak: Decimal,
    sizes: Sizes,
    interval_start: i64,
    interval_since: i64,
}

impl Standing {
    fn at_start(window: GroupingWindow) -> Self {
        Self {
            quantity: Decimal::ZERO,
            peak: Decimal::ZERO,
            sizes: Sizes::default(),
            interval_start: window.start_ms,
            interval_since: window.start_ms,
        }
    }

    /// Whether a range left so differs from one that never held depth: an
    /// empty range's next change opens its interval anew.
    fn holds_depth(&self) -> bool {
        self.quantity > Decimal::ZERO || !self.sizes.0.is_empty()
    }
}

/// Where a [`sweep_resumable`] stopped: every visual range still holding
/// depth just before `cut_ms`, the instant from which the next sweep of the
/// same window and grouping goes on.
#[derive(Debug, Clone)]
pub struct SweepCut {
    /// Every change before it is swept; changes at it are swept again.
    pub cut_ms: i64,
    standing: BTreeMap<GroupKey, Standing>,
}

/// The base-bucket sizes standing in one visual range, each with when its
/// run began, and their counts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sizes(BTreeMap<(Decimal, i64), u32>);

impl Sizes {
    pub(crate) fn add(&mut self, quantity: Decimal, began_ms: i64) {
        *self.0.entry((quantity, began_ms)).or_default() += 1;
    }

    pub(crate) fn remove(&mut self, quantity: Decimal, began_ms: i64) {
        if let Some(count) = self.0.get_mut(&(quantity, began_ms)) {
            *count -= 1;
            if *count == 0 {
                self.0.remove(&(quantity, began_ms));
            }
        }
    }

    /// The largest size standing; zero when none does.
    pub(crate) fn peak(&self) -> Decimal {
        self.0
            .last_key_value()
            .map_or(Decimal::ZERO, |((size, _), _)| *size)
    }

    /// When the largest size standing began (the newest of equal ones): what
    /// a range is dated by ([`VisualLiquidityRun::since_ms`]), so it reads
    /// its largest level on the scale that level reads alone, at every
    /// grouping and wherever the window or a fold's floor clips it.
    pub(crate) fn peak_began_ms(&self) -> Option<i64> {
        self.0.last_key_value().map(|((_, began_ms), _)| *began_ms)
    }

    /// Date every size that began before `floor_ms` from it, as a truncation
    /// of the history dates the runs still standing there.
    fn date_from(&mut self, floor_ms: i64) {
        let early: Vec<((Decimal, i64), u32)> = (self.0.iter())
            .filter(|((_, began_ms), _)| *began_ms < floor_ms)
            .map(|(size, count)| (*size, *count))
            .collect();
        for ((quantity, began_ms), count) in early {
            self.0.remove(&(quantity, began_ms));
            *self.0.entry((quantity, floor_ms)).or_default() += count;
        }
    }
}

/// Return the visual-range lower edge containing `price`.
#[must_use]
pub fn bucket_for_price(price: Decimal, grouping: EffectiveGrouping) -> Decimal {
    (price / grouping.bucket_width).floor() * grouping.bucket_width
}

/// Sweep base RLE runs into summed visual ranges.
///
/// All supplied base runs are considered before the visual-range intersection
/// is tested. This is important for partially visible ranges: off-screen base
/// buckets still contribute to the honest total of the visible range.
#[must_use]
pub fn sweep_grouped_runs<'a>(
    runs: impl IntoIterator<Item = &'a LiquidityRun>,
    coverage: impl IntoIterator<Item = &'a CoverageSegment>,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
) -> GroupedLiquidity {
    let Some(render_end) = render_end(grouping, window) else {
        return GroupedLiquidity::default();
    };
    let coverage: BTreeMap<u64, (i64, Option<i64>)> = coverage
        .into_iter()
        .map(|segment| (segment.generation, (segment.start_ms, segment.end_ms)))
        .collect();
    let groups = collect_groups(
        runs,
        grouping,
        window,
        render_end,
        BTreeMap::new(),
        (None, None),
    );
    let mut output = GroupedLiquidity::default();
    for (key, group) in groups {
        sweep_group(
            key,
            group,
            (window, render_end, grouping.multiple > 1),
            Some(&coverage),
            None,
            &mut output,
        );
    }
    sort_output(&mut output);
    output
}

/// [`sweep_grouped_runs`]'s runs, without transitions, swept so a later
/// sweep of the same grouping and window can go on from where this one
/// stopped: the window's render end, the returned [`SweepCut`].
///
/// With `resume`, a cut an earlier sweep of this grouping and window left,
/// no later than this one's render end and after its start, `runs` need only
/// hold the base runs ending at or after its cut or still open, and only the
/// runs ending at or after it are returned: the ones ending before it are
/// those the earlier sweeps returned, unchanged, so long as no base run they
/// read changed since: no reset, and no truncation after the window's start.
///
/// `dated_from_ms` is the history's
/// [`truncated_through_ms`](crate::history::LiquidityHistory::truncated_through_ms):
/// a base size that began before it is dated from it, as the truncation
/// dated the runs still standing there, so a sweep resumed across a
/// truncation pairs each run's end with its start. Every instant up to it
/// reads one heat scale, so the dating colours nothing differently.
#[must_use]
pub fn sweep_resumable<'a>(
    runs: impl IntoIterator<Item = &'a LiquidityRun>,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
    resume: Option<&SweepCut>,
    dated_from_ms: Option<i64>,
) -> (Vec<VisualLiquidityRun>, Option<SweepCut>) {
    let Some(render_end) = render_end(grouping, window) else {
        return (Vec::new(), None);
    };
    debug_assert!(
        resume.is_none_or(|cut| cut.cut_ms > window.start_ms && cut.cut_ms <= render_end),
        "a sweep resumes only inside its window, at or before its render end"
    );
    let resumed = resume.map_or_else(BTreeMap::new, |cut| {
        (cut.standing.iter())
            .map(|(key, standing)| {
                let mut standing = standing.clone();
                if let Some(floor_ms) = dated_from_ms {
                    standing.sizes.date_from(floor_ms);
                }
                let group = Group {
                    resumed: Some(standing),
                    ..Group::default()
                };
                (*key, group)
            })
            .collect()
    });
    let groups = collect_groups(
        runs,
        grouping,
        window,
        render_end,
        resumed,
        (resume.map(|cut| cut.cut_ms), dated_from_ms),
    );
    let mut output = GroupedLiquidity::default();
    let mut standing = BTreeMap::new();
    for (key, group) in groups {
        let left = sweep_group(
            key,
            group,
            (window, render_end, grouping.multiple > 1),
            None,
            Some(render_end),
            &mut output,
        );
        if let Some(left) = left.filter(Standing::holds_depth) {
            standing.insert(key, left);
        }
    }
    sort_output(&mut output);
    let cut = SweepCut {
        cut_ms: render_end,
        standing,
    };
    (output.runs, Some(cut))
}

/// Where a sweep of `window` stops drawing: its end, or the newest book
/// before it; `None` when the sweep draws nothing.
fn render_end(grouping: EffectiveGrouping, window: GroupingWindow) -> Option<i64> {
    if window.end_ms <= window.start_ms
        || window.price_high <= window.price_low
        || grouping.bucket_width <= Decimal::ZERO
    {
        return None;
    }
    let render_end = window.end_ms.min(window.open_run_end_ms);
    (render_end >= window.start_ms).then_some(render_end)
}

/// The visual ranges `runs` change, into `groups`. After `resumed_at`, a cut
/// whose ranges `groups` holds, a run that began before the cut is already
/// standing there and one that ended before it was swept. A size is dated
/// no earlier than `dated_from_ms` ([`sweep_resumable`]).
fn collect_groups<'a>(
    runs: impl IntoIterator<Item = &'a LiquidityRun>,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
    render_end: i64,
    mut groups: BTreeMap<GroupKey, Group>,
    (resumed_at, dated_from_ms): (Option<i64>, Option<i64>),
) -> BTreeMap<GroupKey, Group> {
    let track_sizes = grouping.multiple > 1;
    // A visual range starts within one width at or below its base bucket, so
    // a base bucket a full width outside the window cannot reach it; only the
    // rest pay for the division, once per distinct base bucket.
    let reach_low = window.price_low - grouping.bucket_width;
    let reach_high = window.price_high + grouping.bucket_width;
    let mut visual: BTreeMap<Decimal, Option<Decimal>> = BTreeMap::new();

    for run in runs {
        if run.start_ms > render_end || run.end_ms.is_some_and(|end_ms| end_ms <= window.start_ms) {
            continue;
        }
        let swept = resumed_at.filter(|cut| run.end_ms.is_some_and(|end_ms| end_ms < *cut));
        if swept.is_some() || run.price_bucket <= reach_low || run.price_bucket >= reach_high {
            continue;
        }
        let Some(price_bucket) = *visual.entry(run.price_bucket).or_insert_with(|| {
            let price_bucket = bucket_for_price(run.price_bucket, grouping);
            let bucket_high = price_bucket + grouping.bucket_width;
            (bucket_high > window.price_low && price_bucket < window.price_high)
                .then_some(price_bucket)
        }) else {
            continue;
        };
        let began_ms = dated_from_ms.map_or(run.start_ms, |floor| run.start_ms.max(floor));
        let key = GroupKey::new(run.generation, run.side, price_bucket);
        let group = groups.entry(key).or_default();
        let standing = resumed_at.is_some_and(|cut| run.start_ms < cut);
        let start_ms = run.start_ms.max(window.start_ms);
        if run.start_ms < window.start_ms && !standing {
            group.began_before_ms = group.began_before_ms.max(Some(run.start_ms));
        }
        if start_ms <= render_end && !standing {
            let start = group.changes.entry(start_ms).or_default();
            start.starts += run.quantity;
            start.observed |= run.start_ms >= window.start_ms;
            if track_sizes {
                group.sizes.push((start_ms, true, run.quantity, began_ms));
            }
        }

        if let Some(end_ms) = run.end_ms
            && end_ms >= window.start_ms
            && end_ms <= render_end
        {
            let end = group.changes.entry(end_ms).or_default();
            if track_sizes {
                group.sizes.push((end_ms, false, run.quantity, began_ms));
            }
            if run.left_view {
                end.left_view += run.quantity;
            } else {
                end.ends += run.quantity;
                end.observed = true;
            }
        }
    }
    groups
}

/// Sweep one visual range's changes into `output`: its runs, and with
/// `coverage` its transitions. With `cut_at`, returns the range as it stood
/// just before its first change at or after that instant.
fn sweep_group(
    key: GroupKey,
    mut group: Group,
    (window, render_end, track_sizes): (GroupingWindow, i64, bool),
    coverage: Option<&BTreeMap<u64, (i64, Option<i64>)>>,
    cut_at: Option<i64>,
    output: &mut GroupedLiquidity,
) -> Option<Standing> {
    let side = key.public_side();
    let Standing {
        mut quantity,
        mut peak,
        sizes: mut standing,
        mut interval_start,
        mut interval_since,
    } = group
        .resumed
        .take()
        .unwrap_or_else(|| Standing::at_start(window));
    let mut cut = None;
    // Added first at an instant: a run that starts and ends at one
    // instant leaves nothing standing.
    group
        .sizes
        .sort_unstable_by_key(|&(at_ms, added, ..)| (at_ms, !added));
    let mut sizes = group.sizes.into_iter().peekable();

    for (timestamp_ms, change) in group.changes {
        if cut.is_none() && cut_at.is_some_and(|cut_ms| timestamp_ms >= cut_ms) {
            cut = Some(Standing {
                quantity,
                peak,
                sizes: standing.clone(),
                interval_start,
                interval_since,
            });
        }
        let before = quantity;
        let after = before - change.ends - change.left_view + change.starts;
        debug_assert!(after >= Decimal::ZERO, "grouped liquidity became negative");
        while let Some((_, added, size, began_ms)) = sizes.next_if(|size| size.0 == timestamp_ms) {
            if added {
                standing.add(size, began_ms);
            } else {
                standing.remove(size, began_ms);
            }
        }
        let peak_before = peak;
        let peak_after = if track_sizes { standing.peak() } else { after };
        if after == before && peak_after == peak_before {
            continue;
        }

        if before > Decimal::ZERO && timestamp_ms > interval_start {
            output.runs.push(VisualLiquidityRun {
                generation: key.generation,
                side,
                price_bucket: key.price_bucket,
                quantity: before,
                peak: peak_before,
                start_ms: interval_start,
                end_ms: timestamp_ms.min(render_end),
                since_ms: interval_since,
            });
        }

        if let Some(coverage) = coverage
            && change.observed
            && after != before
            && timestamp_ms > window.start_ms
            && timestamp_ms < window.end_ms
            && transition_is_inside_coverage(coverage, key.generation, timestamp_ms)
        {
            output.transitions.push(LiquidityTransition {
                generation: key.generation,
                side,
                price_bucket: key.price_bucket,
                timestamp_ms,
                before: before - change.left_view,
                after,
            });
        }
        (quantity, peak) = (after, peak_after);
        interval_start = timestamp_ms;
        // At the window's start with no base run truly starting there,
        // the range stands as its clipped runs left it.
        interval_since = if let Some(began_ms) = standing.peak_began_ms() {
            began_ms
        } else if timestamp_ms == window.start_ms && !change.observed {
            group.began_before_ms.unwrap_or(timestamp_ms)
        } else {
            timestamp_ms
        };
    }

    if quantity > Decimal::ZERO && render_end > interval_start {
        output.runs.push(VisualLiquidityRun {
            generation: key.generation,
            side,
            price_bucket: key.price_bucket,
            quantity,
            peak,
            start_ms: interval_start,
            end_ms: render_end,
            since_ms: interval_since,
        });
    }
    cut.or_else(|| {
        cut_at.map(|_| Standing {
            quantity,
            peak,
            sizes: standing,
            interval_start,
            interval_since,
        })
    })
}

/// Unstable is exact here: a group's intervals and observations are
/// disjoint in time, so no two entries share a whole key.
fn sort_output(output: &mut GroupedLiquidity) {
    output.runs.sort_unstable_by(visual_run_order);
    output.transitions.sort_unstable_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then_with(|| a.generation.cmp(&b.generation))
            .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
    });
}

/// The order a sweep returns its runs in: start, end, generation, side,
/// bucket; no two runs of one sweep share all five.
pub(crate) fn visual_run_order(
    a: &VisualLiquidityRun,
    b: &VisualLiquidityRun,
) -> std::cmp::Ordering {
    a.start_ms
        .cmp(&b.start_ms)
        .then_with(|| a.end_ms.cmp(&b.end_ms))
        .then_with(|| a.generation.cmp(&b.generation))
        .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
        .then_with(|| a.price_bucket.cmp(&b.price_bucket))
}

fn transition_is_inside_coverage(
    coverage: &BTreeMap<u64, (i64, Option<i64>)>,
    generation: u64,
    timestamp_ms: i64,
) -> bool {
    coverage.get(&generation).is_some_and(|(start_ms, end_ms)| {
        timestamp_ms > *start_ms && end_ms.is_none_or(|end_ms| timestamp_ms < end_ms)
    })
}

/// A resting side's rank in deterministic orders: bids before asks.
pub(crate) fn side_key(side: RestingSide) -> u8 {
    match side {
        quantick_orderbook::BookSide::Bid => 0,
        quantick_orderbook::BookSide::Ask => 1,
    }
}

#[cfg(test)]
#[path = "grouping_tests.rs"]
mod grouping_tests;
