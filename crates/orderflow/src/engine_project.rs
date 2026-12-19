//! Building a frame: the settled-half cache, the live edge and the per-request projection.
use std::sync::Arc;
use std::time::Instant;

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use super::price_rows::PriceRows;
use super::{BookEngine, ProjectionLayout, ProjectionRequest, VisibleOrderflow, typical_bar_ms};
use crate::constants::{PAN_INTERVAL, PROJECTION_INTERVAL};
use crate::projection::{HeatBlocks, project_settled_grouped};
use crate::rebuild_cause::PanRefusal;
use crate::{BarTimeline, LiveEdge, PriceWindow, SettledProjection, VolumeDots};

#[path = "engine_project_causes.rs"]
mod causes;

/// The settled half's caches: the half last built, dropped by any
/// invalidation, and the sealed bars' heat it is assembled from, which
/// outlives it because it is keyed by value ([`HeatBlocks`]).
#[derive(Default)]
pub(super) struct SettledCache {
    pub(super) half: Option<ProjectionCache>,
    pub(super) blocks: HeatBlocks,
}

pub(super) struct ProjectionCache {
    built_at: Instant,
    layout: ProjectionLayout,
    /// The price rows this half was built over, held while the axis pans or
    /// zooms inside them.
    pub(super) rows: PriceRows,
    /// Bar-boundary revision represented by this projection.
    timeline_revision: u64,
    /// Settled-history version represented by this projection.
    settled_revision: u64,
    /// The seam this half was cut at: the instant before which every print is
    /// settled, and after which the tape owns them.
    /// Part of the key because it decides the half's content; it snaps to a bar open,
    /// so it moves once a bar. The lane's own left edge is deliberately not here, which
    /// keeps this cache valid while the trader changes the tape's speed.
    seam_ms: Option<i64>,
    /// The candles' level, in ticks, this half was keyed on; `None` when it
    /// holds no dots. A zoom across a ladder step re-keys every closed dot.
    dot_rungs: Option<i64>,
    /// The finished half of the chart, reused until the layout moves or a dirty
    /// revision is old enough to rebuild.
    pub(super) settled: Arc<SettledProjection>,
    /// What the last frame on this half was built from; the same again
    /// draws the same frame, so a request that changes nothing rebuilds nothing.
    live_key: Option<LiveKey>,
}

impl ProjectionCache {
    /// Draw the next frame again over this settled half, even for an
    /// unchanged request: the lane's window moved under it.
    pub(super) fn forget_live_frame(&mut self) {
        self.live_key = None;
    }
}

/// Everything the live half reads besides the settled half it joins: the
/// request, the history and configuration versions, and where the tape is held.
/// The engine reads no clock, so equal keys build equal frames.
#[derive(Debug, PartialEq)]
struct LiveKey {
    request: ProjectionRequest,
    settled_revision: u64,
    config_revision: u64,
    tape_end_ms: Option<i64>,
}

impl BookEngine {
    /// Remember the view's price window so published ladders clip to it. Separate from
    /// [`Self::project`] on purpose: the worker notes it for every request, so the ladder
    /// follows the view even with every heatmap layer off.
    pub fn note_price_window(&mut self, price_range: (f64, f64)) {
        self.view.price_window = match (
            Decimal::from_f64(price_range.0),
            Decimal::from_f64(price_range.1),
        ) {
            (Some(low), Some(high)) if low <= high => Some((low, high)),
            _ => None,
        };
    }

    /// The live edge this frame's lane runs to, and how much market time it
    /// shows: the recent bars' typical duration, put through the lane's own
    /// window setting.
    /// Applied here, not in the timeline, which draws the window it is handed; the
    /// automatic reference travels alongside so the tape's clustering can compare.
    #[must_use]
    pub(super) fn live_edge(&self, request: &ProjectionRequest) -> Option<LiveEdge> {
        if !request.lane {
            return None;
        }
        let reference_ms = typical_bar_ms(request);
        // Both print-only and book-backed feeds have a factual latest event.
        // Only the independent tape advances on the supplied market clock.
        let latest_ms = self.history.latest_ms()?;
        Some(LiveEdge {
            now_ms: request.lane_end_ms(self.config.native_tape(), latest_ms),
            window_ms: self.config.lane_window_ms(reference_ms),
            reference_ms,
            on_newest_bar: request.on_newest_bar,
        })
    }

    /// The bars and lane `request` draws, ending at `live_edge`.
    pub(super) fn timeline(
        &self,
        request: &ProjectionRequest,
        live_edge: Option<LiveEdge>,
    ) -> BarTimeline {
        let timeline = BarTimeline::from_bars(
            request.first_bar_index,
            &request.closed,
            request.partial.as_ref(),
            live_edge,
        )
        .with_lane_lead_ms(request.tape_lead_ms(live_edge))
        .with_lane_lead_capped(request.tape_lead_capped());
        if self.config.native_tape() {
            timeline.with_full_lane_coverage()
        } else {
            timeline
        }
    }

    /// [`Self::project_timed`] with every reading at `cache_now`, so both
    /// halves' timings read zero: for a caller that only drives the cadence.
    pub fn project_at(
        &mut self,
        request: &ProjectionRequest,
        cache_now: Instant,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.project_timed(request, cache_now, || cache_now)
    }

    /// Build the frame for `request`, as of `cache_now`, timing each half on
    /// `clock`.
    ///
    /// The settled half rebuilds only after its history or bar timeline changes, with
    /// the cadence coalescing a burst; the live half is rebuilt every time, because an
    /// accepted print must not wait for a cadence.
    ///
    /// The caller passes the instant and the clock: this crate never reads one
    /// of its own, so a test drives the cache and the diagnostic timings with
    /// any instants it likes.
    pub fn project_timed(
        &mut self,
        request: &ProjectionRequest,
        cache_now: Instant,
        mut clock: impl FnMut() -> Instant,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.view.pan_held = false;
        let rows = PriceRows::next(
            self.settled_cache.half.as_ref().map(|cache| &cache.rows),
            request.price_range,
        );
        let layout = request.layout(&rows);
        match self.pan_frame(request, layout, cache_now) {
            Ok(frame) => {
                self.view.pan_held = true;
                self.projection_cache_hits = self.projection_cache_hits.saturating_add(1);
                return Some(frame);
            }
            Err(refusal) => self.rebuilds.note_pan_refused(refusal),
        }
        let held = self.view.past_tape.take();
        if !self.config.any_layer_enabled() {
            return None;
        }
        let prices = rows.window()?;
        let live_edge = self.live_edge(request);
        let timeline = self.timeline(request, live_edge);
        if timeline.is_empty() {
            return None;
        }
        let dots = request
            .dot_zoom
            .as_ref()
            .filter(|_| self.config.volume_dots.enabled)
            .map(|zoom| VolumeDots::resolve(zoom, &request.closed, request.partial.as_ref()));
        let dot_rungs = dots.as_ref().map(|dots| dots.candle_level_ticks);

        let settled = match &self.settled_cache.half {
            Some(cache)
                if cache.layout == layout
                    && cache.dot_rungs == dot_rungs
                    && cache.seam_ms == timeline.live_boundary_ms()
                    && ((cache.settled_revision == self.settled_revision
                        && cache.timeline_revision == request.timeline_revision)
                        || cache_now.saturating_duration_since(cache.built_at)
                            < PROJECTION_INTERVAL) =>
            {
                self.projection_cache_hits = self.projection_cache_hits.saturating_add(1);
                Arc::clone(&cache.settled)
            }
            _ => {
                let ask = causes::SettledAsk {
                    layout: &layout,
                    dot_rungs,
                    seam_ms: timeline.live_boundary_ms(),
                    timeline_revision: request.timeline_revision,
                };
                let invalidated = self.rebuilds.take_invalidation();
                let cache = self.settled_cache.half.as_ref();
                let cause = ProjectionCache::settled_cause(cache, invalidated, &ask);
                let blocks_before = self.settled_cache.blocks.stats();
                let projection_started = clock();
                let settled = Arc::new(project_settled_grouped(
                    &self.history,
                    &timeline,
                    prices,
                    rows.grouping_span()?,
                    dots.as_ref(),
                    &mut self.settled_cache.blocks,
                ));
                self.last_projection_ms = elapsed_ms(projection_started, clock());
                self.last_projection_cells = settled.cells.len();
                self.last_dropped_cells = settled.dropped_cells;
                self.last_effective_grouping = settled.effective_grouping.bucket_width;
                self.last_effective_grouping_multiple = settled.effective_grouping.multiple;
                self.projection_builds = self.projection_builds.saturating_add(1);
                self.settled_cache.half = Some(ProjectionCache {
                    built_at: cache_now,
                    layout,
                    rows,
                    timeline_revision: request.timeline_revision,
                    settled_revision: self.settled_revision,
                    seam_ms: timeline.live_boundary_ms(),
                    dot_rungs,
                    settled: Arc::clone(&settled),
                    live_key: None,
                });
                self.rebuilds.note_settled(cause);
                causes::journal_settled(
                    &self.symbol,
                    cause,
                    self.last_projection_ms,
                    settled.cells.len(),
                    self.settled_cache.blocks.stats().since(blocks_before),
                );
                settled
            }
        };

        let live_key = LiveKey {
            request: request.clone(),
            settled_revision: self.settled_revision,
            config_revision: self.config_revision,
            tape_end_ms: self.view.tape_end_ms,
        };
        if let (Some(cache), Some(frame)) = (&self.settled_cache.half, &self.last_frame)
            && Arc::ptr_eq(&cache.settled, &settled)
            && cache.live_key.as_ref() == Some(&live_key)
        {
            self.view.past_tape = held;
            return Some(Arc::clone(frame));
        }

        let (fresh, framed) = (
            self.rebuilds.take_settled_fresh(),
            self.last_frame.is_some(),
        );
        let cause =
            ProjectionCache::live_cause(self.settled_cache.half.as_ref(), &live_key, fresh, framed);
        self.rebuilds.note_live(cause);
        let live_started = clock();
        let mut projection = self.project_live_half(&timeline, prices, &settled, dots.as_ref());
        projection.lane_ms = timeline.lane_bounds_ms();
        projection.price_window = Some(prices);
        self.last_live_ms = elapsed_ms(live_started, clock());
        self.last_projection_aggressions = projection.mark_count();
        self.last_projection_liquidity_events = projection.liquidity_events.len();
        self.last_folded_aggressions = projection.folded_aggressions;
        self.last_floored_quantity = projection.floored_quantity;
        self.last_dropped_liquidity_events = projection.dropped_liquidity_events;
        let frame = Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            first_bar_index: request.first_bar_index,
            slot_count: timeline.region_count(),
            live_edge,
            on_newest_bar: request.on_newest_bar,
            volume_dots: dots
                .as_ref()
                .map(|dots| dots.scale(&self.config, request.price_range)),
            tape_overlay: None,
            current_book_live: true,
        });
        // The held tape's heat is painted on the axis as it stands, with no
        // price shift, so it is read on the visible window, not the rows.
        self.view.past_tape = PriceWindow::from_f64_range(request.price_range)
            .and_then(|visible| self.project_past(request, &settled, dots.as_ref(), visible, held));
        self.last_frame = Some(Arc::clone(&frame));
        if let Some(cache) = &mut self.settled_cache.half {
            cache.live_key = Some(live_key);
        }
        Some(frame)
    }

    /// The last frame again, for a request that only moved the visible bars
    /// along the time axis less than [`PAN_INTERVAL`] after the last build;
    /// else why not, `None` when the request moved nothing to pan.
    ///
    /// A drag asks for a new slice every frame, and each one rebuilt the whole
    /// settled half; the pane paints a frame at the bars it was built for, so
    /// the last one stays right, only short of the newly exposed edge, until
    /// the next build. The newest bar is never held: its prints may not wait.
    /// A held tape is no reason to rebuild while the axis stands: its stretch
    /// is keyed on its own clock, not on the bars the candles show, but its
    /// book is read on the axis, which a diagonal drag moves.
    fn pan_frame(
        &self,
        request: &ProjectionRequest,
        layout: ProjectionLayout,
        cache_now: Instant,
    ) -> Result<Arc<VisibleOrderflow>, Option<PanRefusal>> {
        let cache = self.settled_cache.half.as_ref().ok_or(None)?;
        if cache.layout == layout {
            return Err(None);
        }
        // A frame drawn since the last change, never one from before it.
        let axis_moved = cache
            .live_key
            .as_ref()
            .is_none_or(|key| !same_axis(key.request.price_range, request.price_range));
        let refusal = [
            (request.on_newest_bar, PanRefusal::NewestBar),
            (cache.live_key.is_none(), PanRefusal::NoFrame),
            (
                !cache.layout.same_rows_and_lane(&layout),
                PanRefusal::RowsOrLane,
            ),
            (
                cache.timeline_revision != request.timeline_revision,
                PanRefusal::Timeline,
            ),
            (
                self.view.past_tape.is_some() && axis_moved,
                PanRefusal::TapeHeld,
            ),
            (
                cache_now.saturating_duration_since(cache.built_at) >= PAN_INTERVAL,
                PanRefusal::Interval,
            ),
        ]
        .into_iter()
        .find_map(|(refused, reason)| refused.then_some(reason));
        match refusal {
            Some(reason) => Err(Some(reason)),
            None => self.last_frame.clone().ok_or(Some(PanRefusal::NoFrame)),
        }
    }

    /// Whether the last request was answered with an older frame, so the
    /// caller must project again within [`PAN_INTERVAL`] even if nothing new
    /// arrives: the pane stops asking once the drag stops.
    #[must_use]
    pub fn pan_held(&self) -> bool {
        self.view.pan_held
    }

    /// The oldest print the history keeps past its count cap
    /// ([`LiquidityHistory::protected_from_ms`]).
    #[must_use]
    pub fn protected_from_ms(&self) -> Option<i64> {
        self.history.protected_from_ms()
    }
}

/// Whether two `(low, high)` axes are the very same.
fn same_axis(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits()
}

/// Milliseconds from `started` to `ended`, two readings of the caller's clock.
fn elapsed_ms(started: Instant, ended: Instant) -> f32 {
    ended.saturating_duration_since(started).as_secs_f32() * 1000.0
}
