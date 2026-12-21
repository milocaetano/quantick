//! One tier of the tape: the prints of one stretch of the chart, cut out of
//! the retained tape, clustered in the two views a print can be drawn in,
//! refined by the display floors and placed on the chart.
//!
//! The settled and live halves are the same pipeline over two disjoint
//! stretches ([`TierCut`]). The budget fold lives in `fold`.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::LiquidityHistory;
use crate::config::HeatmapConfig;
use crate::grouping::EffectiveGrouping;
use crate::history::CoverageSegment;
use crate::interaction::{
    AggressionCluster, cluster_aggressions, merge_dust_clusters, regionalize_clusters,
    summarize_clusters,
};
use crate::projection::constants::{
    SCREEN_FRACTION_APPROXIMATE_MAX, SCREEN_FRACTION_APPROXIMATE_MIN,
    SCREEN_FRACTION_BOUNDARY_TOLERANCE,
};
use crate::projection::dots::{DotHorizon, VolumeDots, fold_dots, native_grouping, window_start};
use crate::projection::model::{
    AggressionPrimitive, PriceWindow, UnbuiltMarks, normalized_area_size, price_span,
};
use crate::timeline::BarTimeline;

/// Where one tier is cut out of the retained tape: which prints it owns, and
/// which of those belong on the tape rather than in a bar slot.
#[derive(Debug, Clone, Copy)]
pub(in crate::projection) struct TierCut<'a> {
    /// Half-open `[from, until)` in exchange milliseconds.
    pub(in crate::projection) range: (Option<i64>, Option<i64>),
    // Where the tape begins, for the live half; `None` for the settled half.
    // Carried here rather than read off the timeline so the cached settled
    // half never depends on the lane's left edge, which moves with every print.
    pub(in crate::projection) tape_from_ms: Option<i64>,
    /// Where the walk may stop ([`LiquidityHistory::aggressions_between`]).
    /// `None` walks to the newest delivery.
    pub(in crate::projection) reach_ms: Option<i64>,
    /// The volume-dot windows, when the tier keys dots; the tape's window
    /// also decides which prints are the tape's.
    pub(in crate::projection) dots: Option<&'a VolumeDots>,
    /// Keep the native tier's prints before the tape's first window among
    /// the tape's, to be matched with reductions and dropped (`match_native`).
    pub(in crate::projection) match_before_tape: bool,
}

/// The price resolutions the two views cluster on: the slots fuse prints into
/// the candles' visual row, the tape never does.
#[derive(Debug, Clone, Copy)]
pub(in crate::projection) struct TierGrouping {
    /// The adaptive display grouping.
    pub(in crate::projection) slots: EffectiveGrouping,
    /// Capture resolution, always.
    pub(in crate::projection) lane: EffectiveGrouping,
}

/// The clustered prints of one stretch of the chart, in both views.
pub(in crate::projection) struct TierClusters {
    /// Raw prints, placed by the live edge they are measured from.
    pub(in crate::projection) tape: Vec<AggressionCluster>,
    /// Prints read against the bar they belong to.
    pub(in crate::projection) slot: Vec<AggressionCluster>,
    pub(in crate::projection) tape_facts: Option<Vec<AggressionCluster>>,
}

/// Cluster the retained prints timestamped inside `range`, as `[from, until)`.
///
/// The walk starts where [`LiquidityHistory::aggressions_since`] says a cut at
/// `from` can first own a print; the range is still tested per print, since the
/// tape is only *almost* ordered by timestamp.
///
/// With [`TierCut::dots`] every print in the range is kept whatever the price
/// window shows (the painter clips; a dot must not change on a price pan) and
/// folded into dots later (`refine_tier`). A print is the tape's while its tape
/// window starts at or after the tape does, so a window never straddles the
/// divider; a candle dot needs its bar on screen.
pub(in crate::projection) fn cluster_tier(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    coverage: &[CoverageSegment],
    grouping: TierGrouping,
    cut: TierCut<'_>,
    summarizing: bool,
) -> TierClusters {
    let config = history.config();
    let TierCut {
        range: (from_ms, until_ms),
        tape_from_ms,
        reach_ms,
        dots,
        match_before_tape,
    } = cut;
    let mut tape_prints = Vec::new();
    let mut slot_prints = Vec::new();
    for trade in history.aggressions_between(from_ms.unwrap_or(i64::MIN), reach_ms) {
        if from_ms.is_some_and(|from| trade.timestamp_ms < from)
            || until_ms.is_some_and(|until| trade.timestamp_ms >= until)
        {
            continue;
        }
        let on_tape = tape_from_ms.is_some_and(|start| match dots {
            Some(dots) => window_start(trade.timestamp_ms, dots.tape_window_ms) >= start,
            None => trade.timestamp_ms >= start,
        });
        // The live half's prints before the native tape's first window are
        // drawn nowhere, yet still take their share of a reduction, so what
        // a drawn print is matched with never depends on where the lane begins.
        let matched_only = match_before_tape && !on_tape;
        if !matched_only
            && (timeline.locate(trade.timestamp_ms).is_none()
                || (dots.is_none() && prices.y(trade.price).is_none()))
        {
            continue;
        }
        if on_tape || matched_only {
            tape_prints.push(trade);
        }
        // The native tape keys no candle slot. Without dots exactly one pane
        // draws a print, so one execution never reads as two trades; the
        // summary pie, an aggregate of the bar, is the exception.
        if !dots.is_some_and(|dots| dots.native_tape)
            && (summarizing || !on_tape || dots.is_some())
            && (dots.is_none() || timeline.slot_at(trade.timestamp_ms).is_some())
        {
            slot_prints.push(trade);
        }
    }

    if dots.is_some() {
        return TierClusters {
            tape: cluster_aggressions(tape_prints, coverage, grouping.lane, 0),
            slot: cluster_aggressions(slot_prints, coverage, grouping.slots, 0),
            tape_facts: None,
        };
    }

    // Separate windows keep a cluster from straddling the two views.
    TierClusters {
        tape_facts: None,
        tape: cluster_aggressions(
            tape_prints,
            coverage,
            grouping.lane,
            config.live_lane.effective_cluster_ms(
                config.bubble_cluster_ms,
                // No lane means no tape prints; any divisor will do.
                timeline.lane_reference_ms().unwrap_or(1),
            ),
        ),
        slot: cluster_aggressions(
            slot_prints,
            coverage,
            grouping.slots,
            config.bubble_cluster_ms,
        ),
    }
}

/// Apply the display floors, fold what is too small to read, and summarize.
///
/// Volume dots (`dots`) are folded here first, from clusters already matched
/// to reductions, and then take the fixed floor only: the dust merge's moving
/// reference makes marks blink, and the regional fold and summary are what a
/// dot replaces.
pub(in crate::projection) fn refine_tier(
    mut tier: TierClusters,
    config: &HeatmapConfig,
    prints: SizeScale<'_>,
    timeline: &BarTimeline,
    grouping: EffectiveGrouping,
    summarizing: bool,
    dots: Option<(&VolumeDots, DotHorizon)>,
) -> (TierClusters, Vec<(i64, Decimal)>) {
    if let Some((dots, horizon)) = dots {
        let native = native_grouping(config);
        tier.tape = fold_dots(std::mem::take(&mut tier.tape), true, dots, native, horizon);
        tier.slot = fold_dots(std::mem::take(&mut tier.slot), false, dots, native, horizon);
        if dots.native_tape {
            tier.tape_facts = Some(tier.tape.clone());
        }
    }
    let dots = dots.is_some();
    let regionalizing = !dots && config.bubble_region_rows > 1;
    // Counted so the display floor's discard is reported, never silent:
    // each floored cluster's time and quantity, so a caller settling one
    // bar counts only that bar's.
    let mut floored: Vec<(i64, Decimal)> = Vec::new();

    // Applied after association so a hidden small print still counts as the
    // evidence behind an aligned reduction. With the regional fold on, the
    // slot's floor waits until after the fold, so it never thins the summed
    // volume a region reports.
    let floor = config.bubbles.display_floor();
    let mut drop_floored = |clusters: &mut Vec<AggressionCluster>| {
        clusters.retain(|cluster| {
            let kept = floor.shows(cluster.quantity);
            if !kept {
                floored.push((cluster.timestamp_ms, cluster.quantity));
            }
            kept
        });
    };
    drop_floored(&mut tier.tape);
    if !regionalizing {
        drop_floored(&mut tier.slot);
    }

    // The reference is deliberately *not* recomputed: merging must not
    // rescale bubbles that were already readable, and each cluster reads the
    // one in force when it began, so a later scale never re-merges the past.
    if !dots {
        let dust_at = |time_ms: i64| {
            config
                .bubbles
                .dust_quantity(prints.at(time_ms))
                .unwrap_or_default()
        };
        tier.tape = merge_dust_clusters(tier.tape, dust_at, config.bubble_dust_merge_ms);
        tier.slot = merge_dust_clusters(tier.slot, dust_at, config.bubble_dust_merge_ms);
    }

    // Grouping by bar, so a fold never credits one bar with a neighbour's volume.
    let bar_of = |cluster: &AggressionCluster| {
        timeline
            .locate(cluster.timestamp_ms)
            .map(|position| position.bar_index)
    };

    // Same-side clusters in one `bubble_region_rows`-tall region of one bar
    // become one bubble at its point of control. Slots only: on the live lane
    // a region would hold the newest print hostage to an open window.
    if regionalizing {
        let region_width = grouping.bucket_width * Decimal::from(config.bubble_region_rows);
        tier.slot = regionalize_clusters(tier.slot, region_width, config.bubble_region_ms, bar_of);
        drop_floored(&mut tier.slot);
    }

    // The forming bar is summarized too: its pie is a running total.
    if summarizing {
        tier.slot = summarize_clusters(std::mem::take(&mut tier.slot), bar_of);
    }
    (tier, floored)
}

/// What a tier's marks are sized against: a fixed quantity, or the session
/// scale in force when each mark began
/// ([`LiquidityHistory::bubble_size_reference_at`]), so later prints never
/// resize a bubble already drawn.
#[derive(Clone, Copy)]
pub(in crate::projection) enum SizeScale<'a> {
    Fixed(Decimal),
    Prints(&'a LiquidityHistory),
    Summaries(&'a LiquidityHistory),
}

impl SizeScale<'_> {
    /// The `(prints, slots)` scales of `history`'s marks: volume dots read
    /// their own full quantity; slots read the summary scale while summarizing.
    pub(in crate::projection) fn of(
        history: &LiquidityHistory,
        dots: bool,
    ) -> (SizeScale<'_>, SizeScale<'_>) {
        let config = history.config();
        let prints = if dots {
            SizeScale::Fixed(crate::projection::dot_full_quantity(config))
        } else {
            SizeScale::Prints(history)
        };
        let slots = if config.bubble_candle_summary && !dots {
            SizeScale::Summaries(history)
        } else {
            prints
        };
        (prints, slots)
    }

    /// The full-size quantity of a mark begun at `time_ms`.
    pub(in crate::projection) fn at(self, time_ms: i64) -> Decimal {
        match self {
            Self::Fixed(quantity) => quantity,
            Self::Prints(history) => history.bubble_size_reference_at(time_ms),
            Self::Summaries(history) => history.bubble_summary_reference_at(time_ms),
        }
    }
}

/// Place one tier's marks on the chart, each on the scale its view reads on.
///
/// A native tape volume dot uses its quantity-weighted time and price, with
/// the open window at NOW; mixed panes use cell centres; candle dots sit at
/// their bar's slot centre. A tape dot off the price window keeps a y outside
/// `[0, 1]` (the painter clips), so the candle axis never blanks the tape.
pub(in crate::projection) fn tier_primitives(
    marks: TierClusters,
    timeline: &BarTimeline,
    prices: PriceWindow,
    (prints, slots): (SizeScale<'_>, SizeScale<'_>),
    dots: Option<&VolumeDots>,
) -> Vec<AggressionPrimitive> {
    if let Some(dots) = dots.filter(|dots| dots.native_tape)
        && marks.slot.is_empty()
    {
        return native_tape_primitives(marks.tape, timeline, prices, prints, dots);
    }
    let tape_geometry = dots
        .filter(|dots| dots.native_tape)
        .and_then(|dots| TapeExecutionGeometry::resolve(timeline, dots, prices));
    marks
        .tape
        .into_iter()
        .map(|cluster| (cluster, true, prints))
        .chain(
            marks
                .slot
                .into_iter()
                .map(|cluster| (cluster, false, slots)),
        )
        .filter_map(|(cluster, live, reference)| {
            // `locate` places by the live edge, so a settled mark asks for
            // its bar's slot explicitly.
            let x = match (live, dots.is_some()) {
                (true, false) => timeline.locate(cluster.timestamp_ms)?.normalized,
                (false, false) => timeline.locate_in_slot(cluster.timestamp_ms)?.normalized,
                (true, true) if dots.is_some_and(|dots| dots.native_tape) => {
                    tape_geometry.as_ref()?.x(&cluster)?
                }
                (true, true) => {
                    timeline
                        .locate_in_lane_clamped(cluster.timestamp_ms)?
                        .normalized
                }
                (false, true) => {
                    let slot = timeline.slot_at(cluster.first_timestamp_ms)?;
                    let (left, right) = timeline.slot_bounds(slot.index);
                    (left + right) / 2.0
                }
            };
            let y = match (live, dots.is_some()) {
                (_, false) => prices.y(cluster.price)?,
                (true, true) if dots.is_some_and(|dots| dots.native_tape) => {
                    tape_geometry.as_ref()?.y(cluster.price)?
                }
                (true, true) => prices.y_unclamped(level_centre(&cluster))?,
                (false, true) => prices.y(level_centre(&cluster))?,
            };
            let size =
                normalized_area_size(cluster.quantity, reference.at(cluster.first_timestamp_ms));
            Some(aggression_primitive(cluster, x, y, size, live))
        })
        .collect()
}

/// What [`native_tape_primitives`] would place of `clusters`, without
/// building a mark: how many, and where they traded.
pub(in crate::projection) fn native_tape_summary<'a>(
    clusters: impl IntoIterator<Item = &'a AggressionCluster>,
    timeline: &BarTimeline,
    prices: PriceWindow,
    dots: &VolumeDots,
) -> UnbuiltMarks {
    let mut count = 0;
    let price_range = TapeExecutionGeometry::resolve(timeline, dots, prices).and_then(|geometry| {
        price_span(
            clusters
                .into_iter()
                .filter(|cluster| {
                    geometry.x(cluster).is_some() && geometry.y(cluster.price).is_some()
                })
                .inspect(|_| count += 1)
                .map(|cluster| cluster.price),
        )
    });
    UnbuiltMarks { count, price_range }
}

/// Place native facts directly, without another cluster buffer.
pub(in crate::projection) fn native_tape_primitives(
    clusters: impl IntoIterator<Item = AggressionCluster>,
    timeline: &BarTimeline,
    prices: PriceWindow,
    reference: SizeScale<'_>,
    dots: &VolumeDots,
) -> Vec<AggressionPrimitive> {
    let Some(geometry) = TapeExecutionGeometry::resolve(timeline, dots, prices) else {
        return Vec::new();
    };
    let clusters = clusters.into_iter();
    // Reserve only once a mark survives, so hidden/empty frames allocate nothing.
    let capacity = clusters.size_hint().1.unwrap_or(0);
    let mut primitives = Vec::new();
    for cluster in clusters {
        let Some(x) = geometry.x(&cluster) else {
            continue;
        };
        let Some(y) = geometry.y(cluster.price) else {
            continue;
        };
        let size = normalized_area_size(cluster.quantity, reference.at(cluster.first_timestamp_ms));
        if primitives.is_empty() {
            primitives.reserve(capacity);
        }
        primitives.push(aggression_primitive(cluster, x, y, size, true));
    }
    primitives
}

/// One frame's lane geometry, resolved once rather than per tape cell.
/// Equal geometries place a native cell on the same mark.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::projection) struct TapeExecutionGeometry {
    from: Decimal,
    duration: Decimal,
    screen_duration: Option<f64>,
    prices: PriceWindow,
    screen_price_span: Option<f64>,
    window_ms: i64,
    now_window: i64,
    left: f64,
    right: f64,
}

impl TapeExecutionGeometry {
    pub(in crate::projection) fn resolve(
        timeline: &BarTimeline,
        dots: &VolumeDots,
        prices: PriceWindow,
    ) -> Option<Self> {
        let (from, now) = timeline.lane_bounds_ms()?;
        let duration = Decimal::from(now.saturating_sub(from).max(1));
        Some(Self {
            from: Decimal::from(from),
            duration,
            screen_duration: duration.to_f64(),
            prices,
            screen_price_span: prices
                .high
                .checked_sub(prices.low)
                .and_then(|span| span.to_f64()),
            window_ms: dots.tape_window_ms,
            now_window: window_start(now, dots.tape_window_ms),
            right: timeline.live_now_position()?.normalized,
            left: timeline.locate_in_lane_clamped(from)?.normalized,
        })
    }

    /// Floats only for the screen ratio, after the epoch offset is removed in
    /// Decimal; factual fields stay exact.
    fn x(&self, cluster: &AggressionCluster) -> Option<f64> {
        if window_start(cluster.last_timestamp_ms, self.window_ms) == self.now_window {
            return Some(self.right);
        }
        let approximate = self.from.checked_mul(cluster.quantity).and_then(|origin| {
            let offset = cluster.timestamp_quantity.checked_sub(origin)?;
            Some(offset.to_f64()? / cluster.quantity.to_f64()? / self.screen_duration?)
        });
        let fraction = screen_fraction(approximate, || {
            let mean = cluster.timestamp_quantity / cluster.quantity;
            ((mean - self.from) / self.duration).to_f64()
        })?;
        Some(self.left + (self.right - self.left) * fraction.clamp(0.0, 1.0))
    }

    fn y(&self, price: Decimal) -> Option<f64> {
        let approximate = self
            .prices
            .high
            .checked_sub(price)
            .and_then(|offset| Some(offset.to_f64()? / self.screen_price_span?));
        screen_fraction(approximate, || self.prices.y_unclamped(price))
    }
}

/// Native screen positions allow 1e-12 normalized error (under one millionth
/// of a pixel at 16K). Keep the original Decimal division at clip boundaries,
/// for extreme off-axis values, or when checked relative arithmetic fails.
fn screen_fraction(
    approximate: Option<f64>,
    original: impl FnOnce() -> Option<f64>,
) -> Option<f64> {
    approximate
        .filter(|value| {
            value.is_finite()
                && (SCREEN_FRACTION_APPROXIMATE_MIN..=SCREEN_FRACTION_APPROXIMATE_MAX)
                    .contains(value)
                && value.abs() > SCREEN_FRACTION_BOUNDARY_TOLERANCE
                && (value - 1.0).abs() > SCREEN_FRACTION_BOUNDARY_TOLERANCE
        })
        .or_else(original)
}

/// The centre of a dot's level: where it is drawn, on its cell's grid.
pub(in crate::projection) fn level_centre(cluster: &AggressionCluster) -> Decimal {
    cluster.price_bucket + cluster.price_span / Decimal::TWO
}

pub(in crate::projection) fn aggression_primitive(
    cluster: AggressionCluster,
    x: f64,
    y: f64,
    size: f32,
    live: bool,
) -> AggressionPrimitive {
    let matched_fraction = cluster.matched_fraction();
    let buy_share = cluster.buy_share();
    AggressionPrimitive {
        agg_id: cluster.agg_id,
        agg_ids: cluster.agg_ids,
        generation: cluster.generation,
        side: cluster.side,
        consumed_side: cluster.consumed_side,
        quantity: cluster.quantity,
        buy_share,
        live,
        price_bucket: cluster.price_bucket,
        price_span: cluster.price_span,
        price: cluster.price,
        trade_count: cluster.trade_count,
        first_timestamp_ms: cluster.first_timestamp_ms,
        last_timestamp_ms: cluster.last_timestamp_ms,
        timestamp_quantity: cluster.timestamp_quantity,
        matched_quantity: cluster.matched_quantity,
        buy_quantity: cluster.buy_quantity,
        matched_fraction,
        liquidity_event_ids: cluster.liquidity_event_ids,
        x,
        y,
        size,
        folded_marks: 0,
    }
}
