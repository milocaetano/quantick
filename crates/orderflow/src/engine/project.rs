//! Building a frame: the settled-half cache, the live edge and the per-request projection.
use std::sync::Arc;
use std::time::{Duration, Instant};

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use super::price_rows::PriceRows;
use super::{BookEngine, ProjectionLayout, ProjectionRequest, VisibleOrderflow, typical_bar_ms};
use crate::duty_cycle::{DutyCycle, DutyStage};
use crate::projection::{HeatBlockStats, HeatBlocks, project_settled_grouped};
use crate::{BarTimeline, HeatmapConfig, LiveEdge, SettledProjection, VolumeDots};

mod causes;
mod slide;

/// The settled half's caches: the half last built, dropped by any
/// invalidation; the sealed bars' heat it is assembled from, which outlives
/// it because it is keyed by value ([`HeatBlocks`]); and the price rows it
/// was built over, which outlive it so that the grouping, measured on the
/// span they were opened for, moves on a zoom and never on an invalidation
/// in the middle of a drag.
#[derive(Default)]
pub(super) struct SettledCache {
    pub(super) half: Option<ProjectionCache>,
    pub(super) blocks: HeatBlocks,
    pub(super) rows: Option<PriceRows>,
}

/// How long ago, by the caller's clock, the settled half was last built:
/// what an older frame may still answer. The engine reads no clock; the
/// caller that owns one says ([`crate::book_worker::SettledCadence`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettledAge {
    /// Under [`super::PROJECTION_INTERVAL`]: new history waits for the
    /// cadence; a new view rebuilds.
    Recent,
    /// The cadence passed: new history reaches the settled half.
    Due,
}

/// The settled half last built, keyed by what it was built from. New book
/// or trade history alone rebuilds it only once the caller's cadence lets
/// it ([`SettledAge::Due`]); the cache holds no time.
#[derive(Clone)]
pub(super) struct ProjectionCache {
    layout: ProjectionLayout,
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
    /// The finished half of the chart, reused until the layout moves or the
    /// caller's cadence lets in the history it lags.
    pub(super) settled: Arc<SettledProjection>,
    /// What the last frame on this half was built from; the same again
    /// draws the same frame, so a request that changes nothing rebuilds nothing.
    live_key: Option<LiveKey>,
    /// The live half last built on this half, which a later lane clock
    /// slides instead of building again ([`slide::SlideBase`]).
    pub(super) slide_base: Option<slide::SlideBase>,
}

/// Everything the live half reads besides the settled half it joins: the
/// request, the history version, the settings it reads, and where the tape
/// is held. The engine reads no clock, so equal keys build equal frames.
#[derive(Debug, Clone, PartialEq)]
struct LiveKey {
    request: ProjectionRequest,
    settled_revision: u64,
    /// The settings, but for those only a painter reads
    /// ([`HeatmapConfig::without_painter_only`]).
    config: HeatmapConfig,
    tape_end_ms: Option<i64>,
}

impl LiveKey {
    /// Whether a frame built under this key is the live half `other` asks
    /// for: of the held end, the live half reads only whether there is one.
    /// Of the axis it reads nothing: it is built on the price rows, which
    /// the settled half it joins keys on, and the painter's price shift
    /// moves it onto the axis ([`crate::projection::MarketTransform`]).
    fn draws_the_live_half_of(&self, other: &Self) -> bool {
        same_but_axis(&self.request, &other.request)
            && self.settled_revision == other.settled_revision
            && self.config == other.config
            && self.tape_end_ms.is_some() == other.tape_end_ms.is_some()
    }

    /// Whether `other` asks for what this key drew but on a later lane
    /// clock or another price axis: what a slide answers
    /// ([`BookEngine::slide_live`]).
    fn slides_to(&self, other: &Self) -> bool {
        same_but_clock_and_axis(&self.request, &other.request)
            && self.settled_revision == other.settled_revision
            && self.config == other.config
            && self.tape_end_ms == other.tape_end_ms
    }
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
        .with_cap_slots(request.zoom_slots)
        .with_lane_lead_capped(request.tape_lead_capped());
        if self.config.native_tape() {
            timeline.with_full_lane_coverage()
        } else {
            timeline
        }
    }

    /// [`Self::project_timed`] with no timing: for a caller that reads no
    /// stage cost.
    pub fn project(
        &mut self,
        request: &ProjectionRequest,
        age: SettledAge,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.project_with(request, age, &mut Stopwatch(None))
    }

    /// Build the frame for `request`, timing each half on `clock`.
    ///
    /// The settled half is rebuilt when the view asks for another one, each
    /// sealed bar's heat shared from its tile, and for new book or trade
    /// history only at [`SettledAge::Due`], while a layer draws it:
    /// the caller, which owns the clock, coalesces a burst of history into
    /// one rebuild. The live half is rebuilt whenever anything it reads
    /// changed, because an accepted print must not wait.
    ///
    /// The caller passes the clock: this crate never reads one of its own,
    /// so a test drives the diagnostic timings with any instants it likes.
    pub fn project_timed(
        &mut self,
        request: &ProjectionRequest,
        age: SettledAge,
        mut clock: impl FnMut() -> Instant,
    ) -> Option<Arc<VisibleOrderflow>> {
        self.project_with(request, age, &mut Stopwatch(Some(&mut clock)))
    }

    fn project_with(
        &mut self,
        request: &ProjectionRequest,
        age: SettledAge,
        clock: &mut Stopwatch<'_>,
    ) -> Option<Arc<VisibleOrderflow>> {
        let frame = self.project_frame(request, age, clock);
        // A request that draws nothing stops a fold in pieces, so the worker
        // never comes back for it, and keeps the tape drawn.
        if frame.is_none() && self.held_fold_pending() {
            self.stop_held_fold();
        }
        if let Some(frame) = &frame {
            let held = self.view.held.as_ref();
            let column_ms = held.map_or(frame.projection.heat_column_ms, |held| {
                held.shown().heat.column_ms
            });
            if std::mem::replace(&mut self.rebuilds.tape_heat_column_ms, column_ms) != column_ms {
                super::live_tape::journal_tape_heat_column(&self.symbol, column_ms);
            }
        }
        frame
    }

    fn project_frame(
        &mut self,
        request: &ProjectionRequest,
        age: SettledAge,
        clock: &mut Stopwatch<'_>,
    ) -> Option<Arc<VisibleOrderflow>> {
        let rows = PriceRows::next(self.settled_cache.rows.as_ref(), request.price_range);
        self.settled_cache.rows = Some(rows);
        let layout = request.layout(&rows);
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
                    && (age != SettledAge::Due
                        || !self.config.settled_half_drawn()
                        || (cache.settled_revision == self.settled_revision
                            && cache.timeline_revision == request.timeline_revision)) =>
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
                let projection_started = clock.start();
                let settled = Arc::new(project_settled_grouped(
                    &self.history,
                    &timeline,
                    prices,
                    rows.grouping_span()?,
                    dots.as_ref(),
                    &mut self.settled_cache.blocks,
                ));
                self.stats.projection_ms = clock
                    .charge(
                        &mut self.rebuilds.duty,
                        DutyStage::Settled,
                        projection_started,
                    )
                    .as_secs_f32()
                    * 1000.0;
                let tiled = settled.tiles.iter().map(|tile| tile.cells.len());
                self.stats.cells = settled.cells.len() + tiled.sum::<usize>();
                self.stats.dropped_cells = settled.dropped_cells;
                self.stats.effective_grouping = settled.effective_grouping.bucket_width;
                self.stats.effective_grouping_multiple = settled.effective_grouping.multiple;
                self.projection_builds = self.projection_builds.saturating_add(1);
                self.settled_cache.half = Some(ProjectionCache {
                    layout,
                    timeline_revision: request.timeline_revision,
                    settled_revision: self.settled_revision,
                    seam_ms: timeline.live_boundary_ms(),
                    dot_rungs,
                    settled: Arc::clone(&settled),
                    live_key: None,
                    slide_base: None,
                });
                self.rebuilds.note_settled(cause);
                causes::journal_settled(
                    &self.symbol,
                    cause,
                    self.stats.projection_ms,
                    self.stats.cells,
                    self.settled_cache.blocks.stats().since(blocks_before),
                );
                settled
            }
        };

        // Taken past every early return, so a request that draws nothing
        // never loses the held tape.
        let held = self.view.held.take();
        let live_key = LiveKey {
            request: request.clone(),
            settled_revision: self.settled_revision,
            config: self.config.without_painter_only(),
            tape_end_ms: self.view.tape_end_ms,
        };
        if let (Some(cache), Some(frame)) = (&mut self.settled_cache.half, &self.last_frame)
            && Arc::ptr_eq(&cache.settled, &settled)
            && let Some(drawn) = cache.live_key.as_mut()
            && drawn.draws_the_live_half_of(&live_key)
        {
            let folding = held
                .as_ref()
                .is_some_and(super::past_tape::HeldTape::unfinished);
            if *drawn == live_key && !folding {
                self.view.held = held;
                return Some(Arc::clone(frame));
            }
            // Only the held end or the axis moved, or the held tape is still
            // folding: the live half stands. The dots are sized on the axis,
            // and the held tape is all a pass redraws, from what it was
            // folded from unless the axis moved, as its marks are folded on
            // the axis. Its book is read on the rows, as the live half's is,
            // so an axis move reads none.
            let same_axis = same_axis(drawn.request.price_range, request.price_range);
            let frame = if same_axis {
                Arc::clone(frame)
            } else {
                let frame = Arc::new(VisibleOrderflow {
                    volume_dots: dots
                        .as_ref()
                        .map(|dots| dots.scale(&self.config, request.price_range)),
                    ..VisibleOrderflow::clone(frame)
                });
                self.last_frame = Some(Arc::clone(&frame));
                frame
            };
            *drawn = live_key;
            let past = (held, same_axis);
            self.draw_past(request, (&settled, prices), dots.as_ref(), past, clock);
            return Some(frame);
        }

        let ask = slide::SlideAsk {
            key: &live_key,
            settled: &settled,
            timeline: &timeline,
            edge: live_edge,
            dots: dots.as_ref(),
            held: held.is_some(),
        };
        if let Some(frame) = self.slide_live(&ask, clock) {
            if let Some(cache) = &mut self.settled_cache.half {
                cache.live_key = Some(live_key);
            }
            return Some(frame);
        }

        let (fresh, framed) = (
            self.rebuilds.take_settled_fresh(),
            self.last_frame.is_some(),
        );
        let cause =
            ProjectionCache::live_cause(self.settled_cache.half.as_ref(), &live_key, fresh, framed);
        self.rebuilds.note_live(cause);
        let live_started = clock.start();
        let mut projection = self.project_live_half(&timeline, prices, &settled, dots.as_ref());
        projection.lane_ms = timeline.lane_bounds_ms();
        projection.forming_ms = timeline.forming_bounds_ms();
        projection.price_window = Some(prices);
        self.stats.live_ms = clock
            .charge(&mut self.rebuilds.duty, DutyStage::Live, live_started)
            .as_secs_f32()
            * 1000.0;
        self.stats.aggressions = projection.mark_count();
        self.stats.liquidity_events = projection.liquidity_events.len();
        self.stats.folded_aggressions = projection.folded_aggressions;
        self.stats.floored_quantity = projection.floored_quantity;
        self.stats.dropped_liquidity_events = projection.dropped_liquidity_events;
        let frame = Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            first_bar_index: request.first_bar_index,
            slot_count: timeline.region_count(),
            opens: request.opens(),
            live_edge,
            on_newest_bar: request.on_newest_bar,
            volume_dots: dots
                .as_ref()
                .map(|dots| dots.scale(&self.config, request.price_range)),
            tape_overlay: None,
        });
        self.draw_past(
            request,
            (&settled, prices),
            dots.as_ref(),
            (held, false),
            clock,
        );
        self.last_frame = Some(Arc::clone(&frame));
        if let Some(cache) = &mut self.settled_cache.half {
            cache.live_key = Some(live_key);
            cache.slide_base = slide::SlideBase::of(&frame, request);
        }
        Some(frame)
    }

    /// Settled halves built since the engine started or changed symbol.
    #[must_use]
    pub fn settled_builds(&self) -> u64 {
        self.projection_builds
    }

    /// The sealed bars' heat work since the engine started or changed
    /// symbol ([`HeatBlockStats`]): what a pan cost in bands and tiles.
    #[must_use]
    pub fn heat_block_stats(&self) -> HeatBlockStats {
        self.settled_cache.blocks.stats()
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

/// Whether two requests ask for the same thing but the price axis. Every
/// field is named, so one added to the request is a compile error here until
/// it is placed on one side or the other.
fn same_but_axis(a: &ProjectionRequest, b: &ProjectionRequest) -> bool {
    let ProjectionRequest {
        timeline_revision,
        first_bar_index,
        zoom_slots,
        closed,
        partial,
        lane,
        on_newest_bar,
        lane_reference_ms,
        lane_now_ms,
        lane_end_cap_ms,
        price_range: _,
        dot_zoom,
    } = a;
    *timeline_revision == b.timeline_revision
        && *first_bar_index == b.first_bar_index
        && *zoom_slots == b.zoom_slots
        && *lane == b.lane
        && *on_newest_bar == b.on_newest_bar
        && *lane_reference_ms == b.lane_reference_ms
        && *lane_now_ms == b.lane_now_ms
        && *lane_end_cap_ms == b.lane_end_cap_ms
        && *dot_zoom == b.dot_zoom
        && *partial == b.partial
        && *closed == b.closed
}

/// Whether two requests ask for the same thing but the lane's clock and the
/// price axis; every field named, as in [`same_but_axis`].
fn same_but_clock_and_axis(a: &ProjectionRequest, b: &ProjectionRequest) -> bool {
    let ProjectionRequest {
        timeline_revision,
        first_bar_index,
        zoom_slots,
        closed,
        partial,
        lane,
        on_newest_bar,
        lane_reference_ms,
        lane_now_ms: _,
        lane_end_cap_ms,
        price_range: _,
        dot_zoom,
    } = a;
    *timeline_revision == b.timeline_revision
        && *first_bar_index == b.first_bar_index
        && *zoom_slots == b.zoom_slots
        && *lane == b.lane
        && *on_newest_bar == b.on_newest_bar
        && *lane_reference_ms == b.lane_reference_ms
        && *lane_end_cap_ms == b.lane_end_cap_ms
        && *dot_zoom == b.dot_zoom
        && *partial == b.partial
        && *closed == b.closed
}

/// The caller's clock for the diagnostic timings, if it passed one.
pub(super) struct Stopwatch<'a>(Option<&'a mut dyn FnMut() -> Instant>);

impl Stopwatch<'_> {
    pub(super) fn start(&mut self) -> Option<Instant> {
        self.0.as_mut().map(|clock| clock())
    }

    /// Time since `started`; zero without a clock.
    pub(super) fn since(&mut self, started: Option<Instant>) -> Duration {
        match (started, self.start()) {
            (Some(started), Some(ended)) => ended.saturating_duration_since(started),
            _ => Duration::ZERO,
        }
    }

    /// Time since `started`, added to `duty`'s `stage`; zero without a clock.
    pub(super) fn charge(
        &mut self,
        duty: &mut DutyCycle,
        stage: DutyStage,
        started: Option<Instant>,
    ) -> Duration {
        match (started, self.start()) {
            (Some(started), Some(ended)) => {
                let spent = ended.saturating_duration_since(started);
                duty.busy(stage, ended, spent);
                spent
            }
            _ => Duration::ZERO,
        }
    }
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;
