//! Thread-free order-book state machine behind the heatmap.
//!
//! Owns the authoritative [`LiquidityHistory`], synchronization status,
//! diagnostic counters and the projection cache; it has no egui, no channels and no
//! clock besides cache aging. At runtime `orderflow_worker` owns one instance on a
//! dedicated thread and the UI only reads published snapshots.

use std::sync::Arc;
use std::time::Instant;

use quantick_engine::{Bar, Trade};
use quantick_orderbook::{BookLevel, DepthEvent, DepthResyncReason, DepthStatus};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};

use crate::{
    BarTimeline, DotScale, DotZoom, HeatmapConfig, HeatmapProjection, HistoryStatus,
    LiquidityHistory, LiveEdge, PriceWindow, SettledProjection, VolumeDots, project_settled,
    reserved_span_ms,
};

#[path = "engine_live_tape.rs"]
mod live_tape;
#[path = "engine_past_tape.rs"]
mod past_tape;
#[path = "engine_pending.rs"]
mod pending;
#[path = "engine_published.rs"]
mod published;

pub use published::{BookLadder, BookPublished, CaptureStatus, OrderflowHealth};

pub use crate::constants::{
    LADDER_LEVELS_PER_SIDE, PENDING_LANE_REFERENCE_MS, PROJECTION_INTERVAL,
};

/// Quantize the price window before it keys the projection cache, so the sub-pixel
/// auto-fit wiggle of a live book does not force a re-projection. Snapped to ~1/500
/// of its own span; a cached frame is at most that far off vertically.
fn quantize_price(value: f64, span: f64) -> u64 {
    let step = (span / 500.0).max(f64::MIN_POSITIVE);
    ((value / step).round() * step).to_bits()
}

/// Reference price of a snapshot (best bid/ask mid), for sizing the capture
/// bucket. Any level works — only the magnitude matters.
fn snapshot_reference_price(snapshot: &quantick_orderbook::BookSnapshot) -> Option<f64> {
    let best_bid = snapshot.bids().iter().map(|level| level.price()).max();
    let best_ask = snapshot.asks().iter().map(|level| level.price()).min();
    let price = match (best_bid, best_ask) {
        (Some(bid), Some(ask)) => (bid + ask) / Decimal::from(2),
        (Some(price), None) | (None, Some(price)) => price,
        (None, None) => return None,
    };
    price.to_f64()
}

/// Capture bucket for a generation, and how it was decided.
///
/// The instrument's tick, when stated, is the finest bucket that can hold liquidity
/// (finer rows stay empty and stripe the map); the price scale sets the coarsest
/// useful one, since a dense book at a fine bucket explodes into RLE runs. The result
/// is at least one tick and always a whole number of ticks.
fn capture_base(
    price_step: Option<Decimal>,
    reference_price: Option<f64>,
) -> Option<(Decimal, &'static str)> {
    let derived = reference_price.map(adaptive_base);
    let Some(step) = price_step.filter(|step| *step > Decimal::ZERO) else {
        return derived.map(|base| (base, "derived_from_price"));
    };
    match derived.filter(|derived| *derived > step) {
        // Round up to a whole number of ticks: every bucket edge then falls on
        // a real price the instrument can trade at.
        Some(derived) => match (derived / step).ceil().checked_mul(step) {
            Some(base) => Some((base, "price_step_multiple")),
            None => Some((step, "instrument_price_step")),
        },
        None => Some((step, "instrument_price_step")),
    }
}

/// A capture price bucket proportional to the asset's price, snapped to a
/// 1 / 2 / 5 · 10^k step near `price / 65_000` — so BTC (~65k) lands near $1, an
/// index (~130k) near $2, a ~5k contract near $0.1, and FX stays sub-cent.
/// This keeps the RLE run count affordable without per-asset tuning; falls back to the
/// fine default when the price is unusable.
fn adaptive_base(price: f64) -> Decimal {
    if !price.is_finite() || price <= 0.0 {
        return Decimal::new(1, 2);
    }
    let target = (price / 65_000.0).clamp(1e-9, 1e6);
    let pow = 10f64.powf(target.log10().floor());
    let mantissa = target / pow; // in [1, 10)
    let nice = if mantissa < 1.5 {
        1.0
    } else if mantissa < 3.5 {
        2.0
    } else if mantissa < 7.5 {
        5.0
    } else {
        10.0
    };
    Decimal::from_f64(nice * pow).unwrap_or(Decimal::new(1, 2))
}

/// One visible, already-projected order-flow frame.
#[derive(Clone)]
pub struct VisibleOrderflow {
    pub projection: Arc<HeatmapProjection>,
    pub first_bar_index: usize,
    pub slot_count: usize,
    /// The market-time edge used to project this frame.
    pub live_edge: Option<LiveEdge>,
    /// The rungs and size scales this frame's volume dots were built on;
    /// `None` when the frame holds no dots.
    pub volume_dots: Option<DotScale>,
    /// Accepted prints `projection` does not hold yet, beside it.
    pub tape_overlay: Option<Arc<crate::projection::TapeOverlay>>,
    /// Whether the projection's current book is still the book at the pane's
    /// clock: published `true`, answered again by the pane each frame in O(1)
    /// ([`PaneTape::complete_frame`](crate::pane_tape::PaneTape::complete_frame)).
    pub current_book_live: bool,
}

impl VisibleOrderflow {
    /// The oldest global bar slot any heatmap cell covers this frame — the
    /// left boundary of the liquidity map on the chart, `None` when the map painted
    /// nothing. O(visible cells), and the caller only asks while a range-profile
    /// drawing exists — never per trade, never unconditionally per frame.
    #[must_use]
    pub fn first_heat_slot(&self) -> Option<usize> {
        if self.slot_count == 0 {
            return None;
        }
        let min_x0 = self
            .projection
            .cells
            .iter()
            .map(|cell| cell.x0)
            .fold(f64::INFINITY, f64::min);
        if !min_x0.is_finite() {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let region = (min_x0.clamp(0.0, 1.0) * self.slot_count as f64).floor() as usize;
        Some(self.first_bar_index + region.min(self.slot_count - 1))
    }
}

/// Visual identity of one projection request; cache revisions separately prove
/// that equal layouts still describe the same market history and bar timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionLayout {
    first_bar_index: usize,
    slot_count: usize,
    lane: bool,
    on_newest_bar: bool,
    // Compared after `quantize_price` (~1/500 of its span): real pans/zooms rebuild,
    // while the sub-pixel auto-fit wiggle reuses the cached frame, at most ~1/500 of
    // the span off vertically.
    price_low_bits: u64,
    price_high_bits: u64,
}

impl ProjectionLayout {
    #[must_use]
    pub fn new(
        first_bar_index: usize,
        slot_count: usize,
        lane: bool,
        on_newest_bar: bool,
        price_range: (f64, f64),
    ) -> Self {
        let price_span = price_range.1 - price_range.0;
        Self {
            first_bar_index,
            slot_count,
            lane,
            on_newest_bar,
            price_low_bits: quantize_price(price_range.0, price_span),
            price_high_bits: quantize_price(price_range.1, price_span),
        }
    }
}

/// Everything the projection needs from one chart frame, owned so it can cross
/// the worker channel.
#[derive(Debug, Clone)]
pub struct ProjectionRequest {
    /// O(1) identity of the chart's current temporal bar partition.
    pub timeline_revision: u64,
    pub first_bar_index: usize,
    pub closed: Vec<Bar>,
    pub partial: Option<Bar>,
    /// Whether the chart is drawing its live lane this frame.
    pub lane: bool,
    /// Whether the newest bar of the series is inside this slice; only its slot may be
    /// stretched to the live edge.
    pub on_newest_bar: bool,
    /// The automatic lane window, measured over the newest closed bars of the
    /// whole series rather than the visible slice.
    pub lane_reference_ms: Option<i64>,
    /// Current market time supplied by the caller for an independent tape.
    /// Ordinary lanes retain their event-anchored clock when this is `None`.
    pub lane_now_ms: Option<i64>,
    /// The latest instant the lane may end at while nothing is coming to the tape
    /// ([`crate::tape_clock::TapeHold`]): a book still moving does not walk the
    /// prints out of it. `None` is every live tape.
    pub lane_end_cap_ms: Option<i64>,
    pub price_range: (f64, f64),
    /// The rungs the view chose for volume dots ([`HeatmapConfig::volume_dots`]);
    /// `None` from a caller with no canvas, which then gets plain marks.
    /// Not part of [`Self::layout`]: the settled half keys on the candles' level only,
    /// so a new tape window or tape level never rebuilds it.
    pub dot_zoom: Option<DotZoom>,
}

impl ProjectionRequest {
    #[must_use]
    pub fn layout(&self) -> ProjectionLayout {
        ProjectionLayout::new(
            self.first_bar_index,
            self.closed.len() + usize::from(self.partial.is_some()),
            self.lane,
            self.on_newest_bar,
            self.price_range,
        )
    }
}

struct ProjectionCache {
    built_at: Instant,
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
    /// The finished half of the chart, reused until the layout moves or a dirty
    /// revision is old enough to rebuild.
    settled: Arc<SettledProjection>,
}

/// The series' typical bar duration a request carries, or failing that the
/// one its own closed bars suggest: what the lane's window is sized from.
fn typical_bar_ms(request: &ProjectionRequest) -> i64 {
    request
        .lane_reference_ms
        .unwrap_or_else(|| reserved_span_ms(&request.closed))
}

/// Authoritative book/heatmap state machine. See the module docs.
pub struct BookEngine {
    symbol: String,
    config: HeatmapConfig,
    history: LiquidityHistory,
    /// Size the capture bucket from the asset price on the first snapshot.
    /// Cleared once the user sets the base resolution by hand.
    auto_base: bool,
    status: CaptureStatus,
    generation_floor: u64,
    latest_generation: Option<u64>,
    last_snapshot_observed_ms: Option<i64>,
    /// The instrument tick a feed stated, if any; a tape-derived grid defers to it.
    venue_price_step: Option<Decimal>,
    /// The last price the book was seen around, for sizing a bucket when no
    /// tick is known; the tape can name a grid long before, or without, a depth snapshot.
    reference_price: Option<f64>,
    /// Updated only after symbol/generation validation and history acceptance.
    latest_arrival_latency_ms: Option<i64>,
    depth_updates: u64,
    depth_updates_since_summary: u64,
    config_revision: u64,
    last_projection_cells: usize,
    last_projection_aggressions: usize,
    last_projection_liquidity_events: usize,
    last_dropped_cells: usize,
    last_folded_aggressions: usize,
    last_floored_quantity: Decimal,
    last_dropped_liquidity_events: usize,
    last_effective_grouping: Decimal,
    last_effective_grouping_multiple: u32,
    last_projection_ms: f32,
    /// Cost of the half rebuilt on every request, which is the one that has to
    /// stay inside a frame's budget.
    last_live_ms: f32,
    projection_builds: u64,
    projection_cache_hits: u64,
    /// Advances when retained book/trade history can change the settled half.
    /// Unlike cache invalidation, a revision change respects the cadence so a
    /// burst is still coalesced into one rebuild.
    settled_revision: u64,
    projection_cache: Option<ProjectionCache>,
    /// Last successfully built frame. Survives soft cache invalidation so the
    /// UI never flashes to an empty heatmap between rebuilds; cleared by hard
    /// resets (symbol change, grouping reset, capture off).
    last_frame: Option<Arc<VisibleOrderflow>>,
    /// What the view last asked beside its frame: the price window published
    /// ladders clip to, and where the native tape is held.
    view: past_tape::ViewAsk,
}

impl BookEngine {
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        let config = HeatmapConfig::default();
        Self {
            symbol: symbol.into(),
            history: LiquidityHistory::new(config.clone()),
            config,
            auto_base: true,
            venue_price_step: None,
            reference_price: None,
            status: CaptureStatus::Disabled,
            generation_floor: 0,
            latest_generation: None,
            last_snapshot_observed_ms: None,
            latest_arrival_latency_ms: None,
            depth_updates: 0,
            depth_updates_since_summary: 0,
            config_revision: 0,
            last_projection_cells: 0,
            last_projection_aggressions: 0,
            last_projection_liquidity_events: 0,
            last_dropped_cells: 0,
            last_folded_aggressions: 0,
            last_floored_quantity: Decimal::ZERO,
            last_dropped_liquidity_events: 0,
            last_effective_grouping: HeatmapConfig::default().price_grouping,
            last_effective_grouping_multiple: 1,
            last_projection_ms: 0.0,
            last_live_ms: 0.0,
            projection_builds: 0,
            projection_cache_hits: 0,
            settled_revision: 0,
            projection_cache: None,
            last_frame: None,
            view: past_tape::ViewAsk::default(),
        }
    }

    #[cfg(test)]
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Whether the depth map is both recording and allowed to draw.
    #[cfg(test)]
    pub fn depth_visible(&self) -> bool {
        self.config.depth_visible()
    }

    /// Whether any layer (depth map or aggression bubbles) still wants frames.
    #[must_use]
    pub fn any_layer_enabled(&self) -> bool {
        self.config.any_layer_enabled()
    }

    #[cfg(test)]
    pub fn base_capture_grouping(&self) -> Decimal {
        self.config.price_grouping
    }

    /// Reset market-specific history while preserving visual/retention
    /// settings. Capture deliberately returns to off; the app starts a fresh
    /// provider task only after the new feed handle is installed.
    pub fn reset_for_symbol(&mut self, symbol: impl Into<String>) {
        self.symbol = symbol.into();
        self.config.enabled = false;
        // A new market has a new price scale; re-derive the capture bucket and forget
        // the previous venue's tick and price, which would otherwise size the new rows.
        self.auto_base = true;
        self.venue_price_step = None;
        self.reference_price = None;
        self.history = LiquidityHistory::new(self.config.clone());
        self.status = CaptureStatus::Disabled;
        self.generation_floor = 0;
        self.latest_generation = None;
        self.last_snapshot_observed_ms = None;
        self.latest_arrival_latency_ms = None;
        self.depth_updates = 0;
        self.depth_updates_since_summary = 0;
        self.last_projection_cells = 0;
        self.last_projection_aggressions = 0;
        self.last_projection_liquidity_events = 0;
        self.last_dropped_cells = 0;
        self.last_folded_aggressions = 0;
        self.last_floored_quantity = Decimal::ZERO;
        self.last_dropped_liquidity_events = 0;
        self.last_effective_grouping = self.config.price_grouping;
        self.last_effective_grouping_multiple = 1;
        self.last_projection_ms = 0.0;
        self.last_live_ms = 0.0;
        self.projection_builds = 0;
        self.projection_cache_hits = 0;
        self.settled_revision = 0;
        self.projection_cache = None;
        self.last_frame = None;
        self.view.price_window = None;
    }

    /// Commit a capture toggle only after its feed command was accepted.
    pub fn set_enabled(&mut self, enabled: bool, generation_floor: u64) {
        if self.config.enabled == enabled {
            return;
        }
        if !enabled {
            self.mark_gap_at_latest("capture_disabled");
        }
        self.config.enabled = enabled;
        self.generation_floor = generation_floor;
        self.latest_arrival_latency_ms = None;
        self.invalidate_projection();
        if !enabled {
            self.last_frame = None;
        }
        self.status = if enabled {
            CaptureStatus::Connecting
        } else {
            CaptureStatus::Disabled
        };
        self.apply_non_grouping_config();
        self.config_revision = self.config_revision.saturating_add(1);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_CAPTURE_CHANGED",
            symbol = self.symbol.as_str(),
            enabled,
            generation_floor,
            config_revision = self.config_revision,
            action = if enabled { "start_capture" } else { "stop_capture" },
            "book heatmap capture changed"
        );
    }

    /// Mark the existing generation discontinuous before the feed is restarted.
    pub fn prepare_restart(&mut self, generation_floor: u64, reason: &'static str) {
        self.mark_gap_at_latest(reason);
        self.generation_floor = generation_floor;
        self.latest_arrival_latency_ms = None;
        self.status = CaptureStatus::Connecting;
        self.invalidate_projection();
    }

    /// Apply every setting except the capture bucket and the enabled flag.
    ///
    /// The engine owns `price_grouping` (auto-base can rewrite it from live data), so a
    /// UI config update must never carry a stale bucket back in. Grouping changes use
    /// [`apply_grouping_now`](Self::apply_grouping_now) or
    /// [`accept_grouping_restart`](Self::accept_grouping_restart).
    pub fn apply_visual_config(&mut self, mut config: HeatmapConfig) {
        config.price_grouping = self.config.price_grouping;
        config.enabled = self.config.enabled;
        config.sanitize();
        if config == self.config {
            return;
        }
        if config.same_tape_settings(&self.config) {
            // Tick appearance is read by its painter. Keep the tape seal's
            // revision and retained projection: none of their inputs changed.
            self.config = config;
            return;
        }
        self.view.past_tape = None;
        self.config = config;
        self.invalidate_projection();
        if !self.config.any_layer_enabled() {
            // Nothing left to draw: release the frame instead of publishing a stale one.
            self.last_frame = None;
        }
        self.apply_non_grouping_config();
        self.log_config_changed(false, "reproject");
    }

    /// Change the capture bucket immediately (capture disabled or empty
    /// history): retained runs cannot be reinterpreted, so history resets.
    pub fn apply_grouping_now(&mut self, grouping: Decimal) {
        if grouping == self.config.price_grouping {
            return;
        }
        self.auto_base = false;
        match self.history.reset_price_grouping(grouping) {
            Ok(reset) => {
                self.config.price_grouping = grouping;
                self.invalidate_projection();
                self.last_frame = None;
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_GROUPING_RESET",
                    symbol = self.symbol.as_str(),
                    previous_grouping = %reset.previous,
                    current_grouping = %reset.current,
                    dropped_runs = reset.dropped_runs,
                    dropped_aggressions = reset.dropped_aggressions,
                    action = "apply_while_capture_disabled",
                    "base price grouping changed; historical runs were reset honestly"
                );
                self.apply_non_grouping_config();
                self.log_config_changed(true, "reproject");
            }
            Err(error) => {
                self.log_history_error(
                    "grouping_reset",
                    self.latest_generation.unwrap_or(0),
                    &error,
                );
            }
        }
    }

    /// Commit a staged base-grouping change after the feed accepted its
    /// restart command. Until this point the old history remained fully usable.
    pub fn accept_grouping_restart(&mut self, grouping: Decimal, generation_floor: u64) {
        self.auto_base = false;
        match self.history.reset_price_grouping(grouping) {
            Ok(reset) => {
                self.config.price_grouping = grouping;
                self.last_frame = None;
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_GROUPING_RESET",
                    symbol = self.symbol.as_str(),
                    previous_grouping = %reset.previous,
                    current_grouping = %reset.current,
                    dropped_runs = reset.dropped_runs,
                    dropped_aggressions = reset.dropped_aggressions,
                    action = "restart_capture",
                    "accepted capture restart; base grouping and retained L2 history were reset"
                );
                self.log_config_changed(true, "request_capture_restart");
            }
            Err(error) => {
                self.log_history_error(
                    "grouping_reset",
                    self.latest_generation.unwrap_or(0),
                    &error,
                );
            }
        }
        self.apply_non_grouping_config();
        self.prepare_restart(generation_floor, "configuration_restart");
    }

    /// Record a factual aggregate trade for the aggression overlay.
    ///
    /// Aggressions come from the trade stream the chart already consumes, so
    /// the bubble layer records with L2 capture off.
    pub fn record_trade(&mut self, trade: &Trade) {
        if self.config.any_layer_enabled() {
            self.history.record_aggression(trade);
            // The live half draws this print immediately; the revision only schedules the
            // settled half's next cadence rebuild (and its retention pruning).
            self.mark_settled_dirty();
        }
    }

    /// Deterministic shorthand for tests that do not inspect arrival latency.
    #[cfg(test)]
    pub fn handle_depth_event(&mut self, event: DepthEvent) {
        let received_at_ms = match &event {
            DepthEvent::Snapshot { observed_at_ms, .. } => *observed_at_ms,
            DepthEvent::Update { event_time_ms, .. } => *event_time_ms,
            DepthEvent::Status { .. } => 0,
        };
        self.handle_depth_event_at(event, received_at_ms);
    }

    /// Apply one synchronized feed event observed by the UI at `received_at_ms`.
    pub fn handle_depth_event_at(&mut self, event: DepthEvent, received_at_ms: i64) {
        let (symbol, generation) = match &event {
            DepthEvent::Status {
                symbol, generation, ..
            }
            | DepthEvent::Snapshot {
                symbol, generation, ..
            }
            | DepthEvent::Update {
                symbol, generation, ..
            } => (symbol, *generation),
        };
        if !self.config.enabled {
            return;
        }
        if !symbol.eq_ignore_ascii_case(&self.symbol) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_SYMBOL_MISMATCH",
                expected_symbol = self.symbol.as_str(),
                got_symbol = symbol.as_str(),
                generation,
                action = "ignore_event",
                "ignored order-book event for another symbol"
            );
            return;
        }
        let minimum_generation = self
            .latest_generation
            .unwrap_or(self.generation_floor)
            .max(self.generation_floor);
        if generation < minimum_generation {
            tracing::debug!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_STALE_GENERATION",
                symbol = self.symbol.as_str(),
                generation,
                generation_floor = self.generation_floor,
                latest_generation = self.latest_generation,
                minimum_generation,
                action = "ignore_event",
                "ignored queued event from a stopped depth task"
            );
            return;
        }
        self.latest_generation = Some(generation);

        match event {
            DepthEvent::Status { status, .. } => self.handle_status(generation, status),
            DepthEvent::Snapshot {
                observed_at_ms,
                effective_at_ms,
                price_step,
                snapshot,
                ..
            } => {
                self.invalidate_projection();
                self.last_snapshot_observed_ms = Some(observed_at_ms);
                // Remember both, so the tape's own grid can size the bucket
                // later without a second snapshot, and so a venue that did
                // state a tick keeps precedence over one derived from prints.
                if let Some(step) = price_step.filter(|step| *step > Decimal::ZERO) {
                    self.venue_price_step = Some(step);
                }
                // Read once: the helper walks every level on both sides (a full Binance
                // snapshot is five thousand a side); a snapshot with no levels keeps the last price.
                self.reference_price = snapshot_reference_price(&snapshot).or(self.reference_price);
                // Size the bucket before the capture's first snapshot: from the stated tick,
                // else the asset price; skipped once the user picks a base by hand.
                if self.auto_base
                    && matches!(self.history.status(), HistoryStatus::Empty)
                    && let Some((base, source)) = capture_base(price_step, self.reference_price)
                {
                    self.apply_auto_base(base, source);
                }
                if let Err(error) =
                    self.history
                        .install_snapshot(effective_at_ms, generation, snapshot)
                {
                    self.log_history_error("snapshot", generation, &error);
                    self.mark_gap_at_latest("snapshot_rejected");
                    self.status = CaptureStatus::Error;
                } else {
                    self.latest_arrival_latency_ms =
                        crate::feed_lag_ms(received_at_ms, Some(observed_at_ms));
                    self.mark_settled_dirty();
                    tracing::info!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "HEATMAP_SNAPSHOT_APPLIED",
                        symbol = self.symbol.as_str(),
                        generation,
                        observed_at_ms,
                        effective_at_ms,
                        bid_levels = self.history.book().bid_count(),
                        ask_levels = self.history.book().ask_count(),
                        coverage = ?self.history.book().coverage(),
                        action = "open_coverage",
                        "book snapshot installed in heatmap history"
                    );
                }
            }
            DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            } => {
                // An empty delta confirms an unchanged book. With no book to
                // confirm (before a snapshot, after a gap) it is no evidence
                // of anything: drop it without a warning, a gap or a status.
                let confirmation = delta.bids().is_empty() && delta.asks().is_empty();
                if confirmation && !self.history.is_synchronized() {
                    return;
                }
                match self.history.apply_delta(event_time_ms, &delta) {
                    Ok(_) => {
                        self.latest_arrival_latency_ms =
                            crate::feed_lag_ms(received_at_ms, Some(event_time_ms));
                        if !confirmation {
                            self.depth_updates = self.depth_updates.saturating_add(1);
                            self.depth_updates_since_summary =
                                self.depth_updates_since_summary.saturating_add(1);
                        }
                        // Settled heat ends open runs at the book clock, so a
                        // confirmation marks it dirty too (coalesced by the cache).
                        self.mark_settled_dirty();
                    }
                    Err(error) => {
                        self.log_history_error("delta", generation, &error);
                        self.mark_gap_at_latest("delta_rejected");
                        // `apply_delta` may have opened the gap before returning
                        // its error, so force the discontinuity visible even if
                        // `mark_gap_at_latest` found it already open.
                        self.invalidate_projection();
                        self.status = CaptureStatus::Error;
                    }
                }
            }
        }
    }

    fn handle_status(&mut self, generation: u64, status: DepthStatus) {
        self.status = match status {
            DepthStatus::Connecting => CaptureStatus::Connecting,
            DepthStatus::Buffering { .. } => CaptureStatus::Buffering,
            DepthStatus::SnapshotFetching { .. } => CaptureStatus::SnapshotFetching,
            DepthStatus::Synchronized { last_update_id, .. } => CaptureStatus::Live {
                generation,
                last_update_id,
            },
            DepthStatus::Resyncing { reason } => {
                let reason = resync_reason_code(&reason);
                self.mark_gap_at_latest(reason);
                CaptureStatus::Resyncing { reason }
            }
            DepthStatus::Disconnected { error_class } => {
                self.mark_gap_at_latest(error_class);
                CaptureStatus::Disconnected { error_class }
            }
            DepthStatus::Stopped => CaptureStatus::Disabled,
        };
    }

    fn mark_gap_at_latest(&mut self, reason: &'static str) {
        let Some(timestamp_ms) = self.history.latest_book_ms() else {
            return;
        };
        if matches!(self.history.status(), HistoryStatus::Gap { .. }) {
            return;
        }
        if let Err(error) = self.history.mark_gap(timestamp_ms, reason) {
            self.log_history_error("gap", self.latest_generation.unwrap_or(0), &error);
        } else {
            self.mark_settled_dirty();
            self.invalidate_projection();
        }
    }

    fn log_history_error(
        &self,
        operation: &'static str,
        generation: u64,
        error: &dyn std::fmt::Display,
    ) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_HISTORY_REJECTED",
            symbol = self.symbol.as_str(),
            generation,
            operation,
            error = %error,
            action = "wait_for_fresh_snapshot",
            "order-flow history rejected an event"
        );
    }

    fn log_config_changed(&mut self, capture_grouping_changed: bool, action: &'static str) {
        self.config_revision = self.config_revision.saturating_add(1);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_CONFIG_CHANGED",
            symbol = self.symbol.as_str(),
            config_revision = self.config_revision,
            enabled = self.config.enabled,
            retention_ms = self.config.retention_ms,
            price_grouping = %self.config.price_grouping,
            display_grouping = ?self.config.display_grouping,
            opacity = self.config.opacity,
            gamma = self.config.gamma,
            show_aggressions = self.config.show_aggressions,
            bubble_cluster_ms = self.config.bubble_cluster_ms,
            show_liquidity = self.config.show_liquidity,
            show_buy_aggressions = self.config.show_buy_aggressions,
            show_sell_aggressions = self.config.show_sell_aggressions,
            show_aligned_depletion = self.config.show_aligned_depletion,
            show_unattributed_reductions = self.config.show_unattributed_reductions,
            show_gaps = self.config.show_gaps,
            liquidity_correlation_ms = self.config.liquidity_correlation_ms,
            theme = ?self.config.palette,
            capture_grouping_changed,
            action,
            "heatmap configuration changed"
        );
    }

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
    fn live_edge(&self, request: &ProjectionRequest) -> Option<LiveEdge> {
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
        let held = self.view.past_tape.take();
        if !self.config.any_layer_enabled() {
            return None;
        }
        let layout = request.layout();
        let prices = PriceWindow::from_f64_range(request.price_range)?;
        let live_edge = self.live_edge(request);
        let timeline = BarTimeline::from_bars(
            request.first_bar_index,
            &request.closed,
            request.partial.as_ref(),
            live_edge,
        )
        .with_lane_lead_ms(request.tape_lead_ms(live_edge))
        .with_lane_lead_capped(request.tape_lead_capped());
        let timeline = if self.config.native_tape() {
            timeline.with_full_lane_coverage()
        } else {
            timeline
        };
        if timeline.is_empty() {
            return None;
        }
        let dots = request
            .dot_zoom
            .as_ref()
            .filter(|_| self.config.volume_dots.enabled)
            .map(|zoom| VolumeDots::resolve(zoom, &request.closed, request.partial.as_ref()));
        let dot_rungs = dots.as_ref().map(|dots| dots.candle_level_ticks);

        let settled = match &self.projection_cache {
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
                let projection_started = clock();
                let settled = Arc::new(project_settled(
                    &self.history,
                    &timeline,
                    prices,
                    dots.as_ref(),
                ));
                self.last_projection_ms = elapsed_ms(projection_started, clock());
                self.last_projection_cells = settled.cells.len();
                self.last_dropped_cells = settled.dropped_cells;
                self.last_effective_grouping = settled.effective_grouping.bucket_width;
                self.last_effective_grouping_multiple = settled.effective_grouping.multiple;
                self.projection_builds = self.projection_builds.saturating_add(1);
                self.projection_cache = Some(ProjectionCache {
                    built_at: cache_now,
                    layout,
                    timeline_revision: request.timeline_revision,
                    settled_revision: self.settled_revision,
                    seam_ms: timeline.live_boundary_ms(),
                    dot_rungs,
                    settled: Arc::clone(&settled),
                });
                settled
            }
        };

        let live_started = clock();
        let projection = self.project_live_half(&timeline, prices, &settled, dots.as_ref());
        self.last_live_ms = elapsed_ms(live_started, clock());
        self.last_projection_aggressions = projection.aggressions.len();
        self.last_projection_liquidity_events = projection.liquidity_events.len();
        self.last_folded_aggressions = projection.folded_aggressions;
        self.last_floored_quantity = projection.floored_quantity;
        self.last_dropped_liquidity_events = projection.dropped_liquidity_events;
        let frame = Arc::new(VisibleOrderflow {
            projection: Arc::new(projection),
            first_bar_index: request.first_bar_index,
            slot_count: timeline.region_count(),
            live_edge,
            volume_dots: dots
                .as_ref()
                .map(|dots| dots.scale(&self.config, request.price_range)),
            tape_overlay: None,
            current_book_live: true,
        });
        self.view.past_tape = self.project_past(request, &settled, dots.as_ref(), prices, held);
        self.last_frame = Some(Arc::clone(&frame));
        Some(frame)
    }

    /// Mark retained history newer without throwing away the last good frame, which
    /// the cache may serve until the cadence elapses.
    fn mark_settled_dirty(&mut self) {
        self.settled_revision = self.settled_revision.saturating_add(1);
    }

    fn apply_non_grouping_config(&mut self) {
        if let Err(error) = self.history.update_config(self.config.clone()) {
            self.log_history_error("config_update", self.latest_generation.unwrap_or(0), &error);
        }
    }

    /// Adopt a price-derived capture bucket before synchronized book history.
    /// The independent tape may already contain its opening executions.
    fn apply_auto_base(&mut self, base: Decimal, source: &'static str) {
        if base <= Decimal::ZERO || base == self.config.price_grouping {
            return;
        }
        let reset = if self.config.native_tape() {
            self.history.resize_capture_grouping(base)
        } else {
            self.history.reset_price_grouping(base)
        };
        match reset {
            Ok(_) => {
                self.config.price_grouping = base;
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HEATMAP_AUTO_BASE",
                    symbol = self.symbol.as_str(),
                    base = %base,
                    source,
                    action = "size_capture_bucket",
                    "auto-sized L2 capture bucket"
                );
            }
            Err(error) => {
                self.log_history_error("auto_base", self.latest_generation.unwrap_or(0), &error);
            }
        }
    }

    /// Size the capture bucket from the price grid the **tape** prints on.
    ///
    /// A feed states the instrument's tick only inside a depth snapshot, so a replay or
    /// any feed without L2 would stay on the fine default; the tape knows the grid,
    /// because every print lands on it. `reference_price` is the chart's own price
    /// magnitude, which `capture_base` needs to fold a tick up; `None` where the tape
    /// has not shown a price yet.
    ///
    /// A venue-stated step always wins: this is the fallback for a chart that was never
    /// told. Skipped once the trader sets the base by hand. Goes through `capture_base`,
    /// so the ladder and the liquidity map are sized by one rule.
    pub fn size_from_tape(&mut self, step: Decimal, reference_price: Option<Decimal>) {
        // A capture resize discards L2 runs, so never infer a different grid
        // after synchronized depth arrives. `Empty` describes book coverage,
        // not the tape: its opening executions can precede this inference and
        // the native-tape path retains those exact facts in `apply_auto_base`.
        if !self.auto_base
            || self.venue_price_step.is_some()
            || !matches!(self.history.status(), HistoryStatus::Empty)
        {
            return;
        }
        // A book's mid would be the better number, but installing the snapshot that
        // carries one ends `Empty`, so a chart with a book has already returned.
        // `self.reference_price` goes first for the one state between: a snapshot whose
        // levels were read just before `install_snapshot` refused it.
        let reference = self
            .reference_price
            .or_else(|| reference_price.and_then(|price| price.to_f64()));
        // `capture_base`'s labels name the instrument as the source, which is false
        // here where the step was inferred from prints; this log line records that.
        if let Some((base, _)) = capture_base(Some(step), reference) {
            self.apply_auto_base(base, "tape_price_grid");
        }
    }

    pub fn reset_summary_counters(&mut self) {
        self.depth_updates_since_summary = 0;
    }

    #[must_use]
    pub fn health(&self) -> OrderflowHealth {
        let (generation, last_update_id, last_event_ms) = match self.history.status() {
            HistoryStatus::Synced {
                generation,
                last_update_id,
                last_event_ms,
            } => (Some(generation), last_update_id, Some(last_event_ms)),
            HistoryStatus::Gap {
                from_generation, ..
            } => (
                from_generation,
                self.history.book().last_update_id(),
                self.history.latest_book_ms(),
            ),
            HistoryStatus::Empty => (None, None, None),
        };
        let counters = self.history.counters();
        OrderflowHealth {
            enabled: self.config.enabled,
            status: self.status.code(),
            generation,
            last_update_id,
            last_event_ms,
            arrival_latency_ms: self.latest_arrival_latency_ms,
            tape_age: self.history.tape_age(),
            bid_levels: self.history.book().bid_count(),
            ask_levels: self.history.book().ask_count(),
            active_levels: self.history.active_level_count(),
            archived_runs: self.history.archived_run_count(),
            aggression_count: self.history.aggression_count(),
            history_bytes: self.history.approximate_history_bytes(),
            projection_cells: self.last_projection_cells,
            projection_aggressions: self.last_projection_aggressions,
            projection_liquidity_events: self.last_projection_liquidity_events,
            dropped_cells: self.last_dropped_cells,
            folded_aggressions: self.last_folded_aggressions,
            floored_quantity: self.last_floored_quantity,
            dropped_liquidity_events: self.last_dropped_liquidity_events,
            effective_grouping: self.last_effective_grouping,
            effective_grouping_multiple: self.last_effective_grouping_multiple,
            projection_ms: self.last_projection_ms,
            live_ms: self.last_live_ms,
            projection_builds: self.projection_builds,
            projection_cache_hits: self.projection_cache_hits,
            config_revision: self.config_revision,
            last_snapshot_observed_ms: self.last_snapshot_observed_ms,
            depth_updates: self.depth_updates,
            depth_updates_since_summary: self.depth_updates_since_summary,
            snapshots: counters.snapshots,
            gaps: counters.gaps,
            aggressions_evicted: counters.aggressions_evicted,
            runs_evicted: counters.runs_evicted,
        }
    }

    /// Snapshot everything the UI needs, cheap enough to run per event batch.
    #[must_use]
    pub fn published(&self) -> BookPublished {
        BookPublished {
            status: self.status.clone(),
            health: self.health(),
            // Gated on visibility, not capture: a recorder nobody watches must not pay
            // for these pixels. Any flow layer, not just the depth map, because this
            // instant anchors the tape; read off `latest_ms` so a prints-only chart has a now.
            live_end_ms: if self.config.any_layer_enabled() {
                self.history.latest_ms()
            } else {
                None
            },
            base_price_grouping: self.config.price_grouping,
            frame: self.last_frame.clone(),
            past_tape: self.view.past_tape.clone(),
            tape_retained_from_ms: self.history.tape_retained_from_ms(),
            ladder: self.ladder(),
        }
    }

    /// Cut the bounded ladder for [`Self::published`]: the best-first levels
    /// of each side clipped to the last known view window, plus the raw best
    /// bid/ask. Runs per event batch, so the work is bounded by construction:
    /// at most [`LADDER_LEVELS_PER_SIDE`] levels per side are visited through
    /// `BTreeMap::range` — never a full book scan.
    fn ladder(&self) -> Option<Arc<BookLadder>> {
        // Visibility, not capture: with the map hidden nothing consumes the
        // ladder, so the per-batch copy is pure waste.
        if !self.config.depth_visible() || !self.history.book().is_initialized() {
            return None;
        }
        let book = self.history.book();
        // Book levels were validated on ingestion, so this cannot fail; `filter_map` is
        // just the non-panicking way to say so.
        let level =
            |(&price, &quantity): (&Decimal, &Decimal)| BookLevel::new(price, quantity).ok();
        let (bids, asks): (Vec<BookLevel>, Vec<BookLevel>) = match self.view.price_window {
            Some((low, high)) => (
                book.bids()
                    .range(low..=high)
                    .rev()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
                book.asks()
                    .range(low..=high)
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
            ),
            None => (
                book.bids()
                    .iter()
                    .rev()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
                book.asks()
                    .iter()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
            ),
        };
        Some(Arc::new(BookLadder {
            best_bid: book.best_bid(),
            best_ask: book.best_ask(),
            bids,
            asks,
        }))
    }
}

fn resync_reason_code(reason: &DepthResyncReason) -> &'static str {
    match reason {
        DepthResyncReason::SnapshotTooOld { .. } => "snapshot_too_old",
        DepthResyncReason::SequenceGap { .. } => "sequence_gap",
        DepthResyncReason::SnapshotAttemptsExhausted { .. } => "snapshot_attempts_exhausted",
        DepthResyncReason::SourceRestarted { cause } => cause,
    }
}

/// Milliseconds from `started` to `ended`, two readings of the caller's clock.
fn elapsed_ms(started: Instant, ended: Instant) -> f32 {
    ended.saturating_duration_since(started).as_secs_f32() * 1000.0
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod engine_tests;

#[cfg(test)]
#[path = "engine_clock_tests.rs"]
mod clock_tests;

#[cfg(test)]
#[path = "engine_opening_tests.rs"]
mod opening_tests;

#[cfg(test)]
#[path = "engine_native_tape_tests.rs"]
mod native_tape_tests;

#[cfg(test)]
#[path = "engine_past_tape_tests.rs"]
mod past_tape_tests;

#[cfg(test)]
#[path = "engine_past_heat_tests.rs"]
mod past_heat_tests;

#[cfg(test)]
#[path = "engine_tape_seal_tests.rs"]
mod tape_seal_tests;

#[cfg(test)]
#[path = "engine_book_carry_tests.rs"]
mod book_carry_tests;
