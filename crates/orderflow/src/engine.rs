//! Thread-free order-book state machine behind the heatmap.
//!
//! Owns the authoritative [`LiquidityHistory`], synchronization status,
//! diagnostic counters and the projection caches; it has no egui, no channels and no
//! clock: the caller says when the settled half may take new history. At runtime `orderflow_worker` owns one instance on a
//! dedicated thread and the UI only reads published snapshots.

use std::sync::Arc;

use rust_decimal::Decimal;

use crate::{HeatmapConfig, LiquidityHistory};

#[path = "engine_auto_base.rs"]
mod auto_base;
#[path = "engine_frame.rs"]
mod frame;
#[path = "engine_ingest.rs"]
mod ingest;
#[path = "engine_live_tape.rs"]
mod live_tape;
#[path = "engine_past_tape.rs"]
mod past_tape;
#[path = "engine_pending.rs"]
mod pending;
#[path = "engine_price_rows.rs"]
mod price_rows;
#[path = "engine_project.rs"]
mod project;
#[path = "engine_published.rs"]
mod published;
#[path = "engine_readout.rs"]
mod readout;
#[path = "engine_settings.rs"]
mod settings;

use frame::typical_bar_ms;
pub use frame::{ProjectionLayout, ProjectionRequest, VisibleOrderflow};
pub use project::SettledAge;
use project::SettledCache;
pub use published::{BookLadder, BookPublished, CaptureStatus, OrderflowHealth};
// The sibling test modules glob-import `super::*`; keep the names they used
// before this module was split.
#[cfg(test)]
use {
    crate::{BarTimeline, DotZoom, HeatmapProjection, HistoryStatus, LiveEdge, PriceWindow},
    auto_base::{adaptive_base, capture_base},
    quantick_engine::{Bar, Trade},
    quantick_orderbook::{BookLevel, DepthEvent, DepthResyncReason, DepthStatus},
    rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _},
    std::time::Instant,
};

pub use crate::constants::{
    LADDER_LEVELS_PER_SIDE, PAN_INTERVAL, PENDING_LANE_REFERENCE_MS, PROJECTION_INTERVAL,
};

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
    /// Unlike cache invalidation, a revision change rebuilds only when the
    /// caller asks for fresh history, so a burst is coalesced into one rebuild.
    settled_revision: u64,
    settled_cache: SettledCache,
    /// Why each projection was rebuilt, counted by cause.
    rebuilds: crate::rebuild_cause::RebuildRecord,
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
            history: LiquidityHistory::new(price_rows::history_config(&config)),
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
            settled_cache: SettledCache::default(),
            rebuilds: crate::rebuild_cause::RebuildRecord::default(),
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
        self.history = LiquidityHistory::new(price_rows::history_config(&self.config));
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
        self.settled_cache = SettledCache::default();
        self.rebuilds = crate::rebuild_cause::RebuildRecord::default();
        self.last_frame = None;
        self.view.pan_held = false;
        self.view.price_window = None;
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

    /// Mark retained history newer without throwing away the last good frame, which
    /// the cache may serve until the caller asks for fresh history.
    fn mark_settled_dirty(&mut self) {
        self.settled_revision = self.settled_revision.saturating_add(1);
    }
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

#[cfg(test)]
#[path = "engine_live_perf_tests.rs"]
mod live_perf_tests;

#[cfg(test)]
#[path = "engine_rebuild_cause_tests.rs"]
mod rebuild_cause_tests;
