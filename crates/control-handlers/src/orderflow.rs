//! Order-flow projections — the book, the tape, and the three layers drawn
//! over them.
//!
//! Six scopes under one owner module. Every one of them reads the frame the
//! application last published and nothing else: a capture never asks the book
//! worker for fresh state, because one requested scope must not advance
//! another scope underneath the same capture, and never rebuilds a projection,
//! because a capture runs on the UI thread under `CONTROL_UI_BUDGET_US`.
//!
//! What these scopes deliberately do *not* republish is the order-flow health
//! counters. `health.summary` already carries them, in full, and one number
//! with two homes drifts. These scopes carry the market content — prices,
//! quantities, ladders and the setup they are drawn with — which is what an
//! agent asked to "read the order flow" actually needs.
//!
//! Provenance is stated where it is not obvious. Book levels are what the
//! venue published, so they are band limits and not inference. Trade
//! aggression is the venue's own side where a venue reports one and the tick
//! rule where it does not; the feed scope owns that declaration for the market
//! as a whole and it is named here rather than restated per level.
//!
//! The workspace hands each pane over through [`OrderflowPane`]: its footprint
//! setup, its opening-scale rule, and — where it has one — its engine's
//! published frame as [`OrderflowEngine`]. Everything the scopes decide from
//! those is here. The sixth, the settings panel's state, reads the tab and not
//! a pane, painted or not.

mod constants;
mod flow_execution;
pub use flow_execution::FlowExecutionSnapshot;

use quantick_control::{
    id::{ModuleId, SnapshotScopeId},
    limits::CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE,
    registry::ModuleDescriptor,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{ORDERFLOW_BUBBLES_SCOPE_ID, ORDERFLOW_MODULE_ID};
use quantick_control_host::{
    projection::{CaptureContext, ProjectionRegistryError},
    wire::{
        AvailabilitySnapshot, PaneSideDto, available, canonical_decimal, canonical_f32,
        unavailable, wire_usize,
    },
};
use quantick_orderbook::BookLevel;
use quantick_orderflow::{
    DisplayGrouping, HeatmapConfig,
    engine::{BookLadder, CaptureStatus, OrderflowHealth},
};
use quantick_stores::footprint_config::{FootprintConfig, FootprintStyle};
use quantick_stores::ui_state::{AssetFolds, OrderFlowPanel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::orderflow_settings::{SETTINGS_SCOPE_ID, SettingsSnapshot, TabSettingsSnapshot};
use crate::tabs::OpenTabs;
use crate::wire::bubble_preset::BubbleAssetSnapshot;
use crate::wire::tape_view::{LaneWindowSnapshot, SETTING_DECIMAL_PLACES, lane_window};
use quantick_control_host::projection::ProjectionRegistry;

pub const TAPE_SCOPE_ID: &str = "orderflow.tape";

pub const FOOTPRINT_SCOPE_ID: &str = "orderflow.footprint";

pub const HEATMAP_SCOPE_ID: &str = "orderflow.heatmap";

pub const L2_SCOPE_ID: &str = "orderflow.l2";

pub const SCHEMA_VERSION: u32 = 1;

/// Where the aggressor side on this tape comes from. The feed scope owns the
/// per-market declaration; this names the rule so a reader of the tape scope
/// alone is not left guessing whether a side was reported or derived.
pub const AGGRESSION_PROVENANCE: &str = "venue_reported_side_or_tick_rule";

/// What a book level is: a price the venue published a resting quantity at.
/// Not an inference, and not a trade.
pub const BOOK_PROVENANCE: &str = "venue_published_depth";

/// A pane with no order-flow engine attached reports this rather than an empty
/// book, an empty tape or a zeroed setup.
pub const NO_ENGINE: &str = "order_flow_engine_not_attached_to_this_pane";

/// Revision rows are never serialized. The footprint setup's debug string and
/// the engine's `IdenticalConfig` compare every field exactly, including
/// floats that prevent deriving `Eq` on the configs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrderflowRevisionKey {
    pub tab_id: u64,
    pub panes: Vec<PaneOrderflowRevisionKey>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaneOrderflowRevisionKey {
    pub pane_id: u64,
    pub footprint_visible: bool,
    pub footprint_overridden: bool,
    pub footprint_setup: String,
    pub engine: Option<EngineRevisionKey>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineRevisionKey {
    enabled: bool,
    depth_visible: bool,
    lane_depth_visible: bool,
    bubbles: bool,
    lane_bubbles: bool,
    lane_enabled: bool,
    status: &'static str,
    grouping: rust_decimal::Decimal,
    gaps: Vec<BookGapSnapshot>,
    book_held_at_ms: Option<i64>,
    config: IdenticalConfig,
}

/// The whole engine config, compared by [`HeatmapConfig::identical`]: as exact
/// as its `Debug` rendering, without formatting it at every capture.
#[derive(Clone, Debug)]
struct IdenticalConfig(HeatmapConfig);

impl PartialEq for IdenticalConfig {
    fn eq(&self, other: &Self) -> bool {
        self.0.identical(&other.0)
    }
}

/// `identical` is reflexive, a NaN field included.
impl Eq for IdenticalConfig {}

impl EngineRevisionKey {
    pub fn from_config(
        config: &HeatmapConfig,
        status: &quantick_orderflow::engine::CaptureStatus,
        grouping: rust_decimal::Decimal,
    ) -> Self {
        Self {
            enabled: config.enabled,
            depth_visible: config.depth_visible(),
            lane_depth_visible: config.lane_depth_visible(),
            bubbles: config.show_aggressions,
            lane_bubbles: config.lane_aggressions_visible(),
            lane_enabled: config.lane_enabled(),
            status: status.code(),
            grouping,
            gaps: Vec::new(),
            book_held_at_ms: None,
            config: IdenticalConfig(config.clone()),
        }
    }

    /// The same key over what the heatmap scope reports of the book besides its
    /// setup: why it is missing, and where a hold stopped it.
    #[must_use]
    pub fn with_book(
        self,
        gaps: &[quantick_orderflow::projection::GapPrimitive],
        book_held_at_ms: Option<i64>,
    ) -> Self {
        Self {
            gaps: book_gap_rows(gaps),
            book_held_at_ms,
            ..self
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeSnapshot {
    pub tabs: Vec<TabTapeSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabTapeSnapshot {
    pub tab_id: WireU64,
    pub panes: Vec<PaneTapeSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneTapeSnapshot {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    pub engine: AvailabilitySnapshot,
    pub tape: Option<TapeStateSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeStateSnapshot {
    pub enabled: bool,
    /// Where the aggressor side comes from on this tape.
    pub aggression_provenance: String,
    /// Venue time of the newest print the order-flow engine has seen.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub last_event_unix_ms: Option<i64>,
    /// How far behind the newest print the tape was running at the instant
    /// this capture was taken. Absent while replaying — a recording is played
    /// on its own clock and is never late — and before anything has arrived.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub age_ms: Option<i64>,
    /// The right edge of the live lane, in venue time. Absent when no flow
    /// layer is drawn: a chart with no lane has no edge, and the newest print
    /// the engine happens to have seen is not one.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub live_end_unix_ms: Option<i64>,
    /// The live lane is drawn, and how its window is chosen.
    pub live_lane_enabled: bool,
    pub live_lane_window: LaneWindowSnapshot,
}

impl TapeStateSnapshot {
    pub fn from_published(
        config: &HeatmapConfig,
        health: &quantick_orderflow::engine::OrderflowHealth,
        age_ms: Option<i64>,
        live_end_unix_ms: Option<i64>,
    ) -> Self {
        Self {
            enabled: health.enabled,
            aggression_provenance: AGGRESSION_PROVENANCE.to_owned(),
            last_event_unix_ms: health.last_event_ms,
            age_ms,
            live_end_unix_ms,
            live_lane_enabled: config.lane_enabled(),
            live_lane_window: lane_window(config.lane_window()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintSnapshot {
    pub tabs: Vec<TabFootprintSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabFootprintSnapshot {
    pub tab_id: WireU64,
    pub panes: Vec<PaneFootprintSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneFootprintSnapshot {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    /// The candle footprint layer is drawn on this chart.
    pub visible: bool,
    /// True when this chart carries its own footprint setup rather than the
    /// window's shared one.
    pub overridden: bool,
    pub setup: FootprintSetupSnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintSetupSnapshot {
    /// `split`, `ladder`, `bid_ask`, `cluster` or `auto` — how each ladder is
    /// read. `auto` is not a look of its own: it picks the richest reading the
    /// zoom can pay for, again on every frame.
    pub style: String,
    /// A level is imbalanced when one side exceeds the diagonal other side by
    /// this factor.
    pub imbalance_ratio: CanonicalDecimal,
    /// Quantity a level must reach before the ratio is applied at all, so a
    /// one-lot against nothing is not called an imbalance.
    pub imbalance_minimum_quantity: Option<CanonicalDecimal>,
    /// Consecutive imbalanced levels that make a stacked zone.
    pub stacked_count: WireU64,
    pub show_point_of_control: bool,
    pub show_numbers: bool,
    pub show_delta_totals: bool,
    /// The configured candle width at which one summary number per row
    /// starts, in both zoom directions, measured at a detail scale of 1.
    /// Never above `detailed_from_px`: the effective entry the chart uses,
    /// ordered under Detailed while the stored setting keeps its own value.
    #[serde(default)]
    #[schemars(extend("x-unit" = "pixels"))]
    pub compact_from_px: Option<CanonicalDecimal>,
    /// Candle width at which the ladder's full detail starts, in both zoom
    /// directions; styles with more columns keep their ratio to it.
    #[serde(default)]
    #[schemars(extend("x-unit" = "pixels"))]
    pub detailed_from_px: Option<CanonicalDecimal>,
    /// The detail scale both widths are stretched by: a level starts near its
    /// `*_from_px` times this, in candle pixels on screen. The product is
    /// capped at the deepest zoom, and a style's own text floor can raise
    /// it, so it is a configured entry, not a measured one.
    #[serde(default)]
    pub detail_scale: Option<CanonicalDecimal>,
    /// The shortest a profile band may draw before neighbouring prices merge
    /// into one band ("min band height").
    #[serde(default)]
    #[schemars(extend("x-unit" = "pixels"))]
    pub profile_row_px: Option<CanonicalDecimal>,
    /// The shortest a row with numbers may draw before neighbouring prices
    /// merge ("min number row height"); the one-number level keeps a pixel
    /// under it.
    #[serde(default)]
    #[schemars(extend("x-unit" = "pixels"))]
    pub number_row_px: Option<CanonicalDecimal>,
}

impl From<&FootprintConfig> for FootprintSetupSnapshot {
    fn from(config: &FootprintConfig) -> Self {
        Self {
            style: footprint_style_name(config.style).to_owned(),
            imbalance_ratio: canonical_decimal(config.imbalance_ratio),
            imbalance_minimum_quantity: config.imbalance_min_qty.map(canonical_decimal),
            stacked_count: wire_usize(config.stacked_count),
            show_point_of_control: config.show_poc,
            show_numbers: config.show_numbers,
            show_delta_totals: config.show_delta_totals,
            compact_from_px: canonical_f32(config.effective_compact_from_px(), 2),
            detailed_from_px: canonical_f32(config.detailed_from_px, 2),
            detail_scale: canonical_f32(config.detail_scale, 2),
            profile_row_px: canonical_f32(config.profile_row_px, 2),
            number_row_px: canonical_f32(config.number_row_px, 2),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BubblesSnapshot {
    pub tabs: Vec<TabBubblesSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabBubblesSnapshot {
    pub tab_id: WireU64,
    pub panes: Vec<PaneBubblesSnapshot>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpeningScaleSnapshot {
    pub tape: Option<bool>,
    pub candle: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneBubblesSnapshot {
    /// Independent reversible preferences, readable even when marks are hidden.
    #[serde(default)]
    pub opening_scale: OpeningScaleSnapshot,
    /// Retained executions aggregated into visible FLOW regions, separate from native Tape.
    #[serde(default)]
    pub flow_execution: Option<FlowExecutionSnapshot>,
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    pub engine: AvailabilitySnapshot,
    pub bubbles: Option<BubblesStateSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BubblesStateSnapshot {
    /// Independent final-radius gains; 1 preserves the selected preset's sizes.
    #[serde(default)]
    pub display_scale: BubbleDisplayScaleSnapshot,
    /// Whole-look selection, including unbound views; empty after defaults.
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub tick_bubbles: Option<crate::wire::tick_bubbles::TickBubblesSnapshot>,
    /// Chart-only presets available for this asset.
    #[serde(default)]
    pub tick_presets: Vec<String>,
    /// Aggression bubbles are drawn over the chart. Beside the native tape,
    /// FLOW draws regional execution totals on the tick candles;
    /// `layers.visibility` names any block.
    pub enabled: bool,
    /// And over the live lane, which is a separate switch.
    pub lane_enabled: bool,
    /// Where the aggression these bubbles draw comes from.
    pub aggression_provenance: String,
    /// The exact quantity the trader's own display floor keeps off the canvas.
    /// Floored, not dropped: it is still in the totals.
    pub floored_quantity: CanonicalDecimal,
    /// Bubbles use volume dots with a buy/sell pie. The ordinary chart and
    /// lane use dots keyed by bars or market-time windows and price levels.
    /// On the native tape, dots use quantity-weighted trade time and price;
    /// the forming dot rides the right edge. Nearby recent prints may merge;
    /// once they leave the live aggregation region, their membership stays
    /// fixed while time and price axes transform their coordinates. The
    /// default area scale follows the largest visible dot, drawn at the full
    /// radius; neighbours may overlap. Grouping changes start a
    /// new grouping; final-radius gains preserve it. The bubble setting `overlap_merge` is
    /// switched by `layers.visibility.set` as layer `bubble_overlap_merge`.
    #[serde(default)]
    pub overlap_merge: bool,
    /// The tape is the native tape: each print at its own execution time
    /// and price, on the market clock over the whole window, with one price
    /// axis fitted by its prints (manual Y allowed). Beside the tick candles
    /// it keeps its share of the pane behind a draggable divider, and moving
    /// or zooming the candles never changes it. The tape the pane builds, not
    /// the switch: true whenever `tape_only` is, and beside the candles only
    /// with the tape on and `overlap_merge` (volume dots) on. The request is
    /// the lane setting `native_tape`, one of the asset's bubble settings
    /// (see `asset`), read back by `layers.visibility` as layer `native_tape`.
    #[serde(default)]
    pub native_tape: bool,
    /// Dense historical tape depth uses labelled duration-weighted averages;
    /// current constant intervals remain exact.
    #[serde(default)]
    pub depth_time_averaging: bool,
    /// The strip between the last candle and the tape previews the current
    /// book, read exactly while it is current. The lane setting
    /// `forward_book_preview`, one of the asset's bubble settings.
    #[serde(default)]
    pub forward_book_preview: bool,
    /// Native dots retain their factual groups. An optional viewport scale
    /// changes their common presentation reference and radius after grouping.
    #[serde(default)]
    pub stable_size: bool,
    /// The quantity drawn at the configured maximum radius for stable native
    /// Tape with a fixed display reference. Its minimum radius remains visible;
    /// area above that minimum grows with quantity up to this amount. Separate
    /// from `volume_dots.volume_dot_full_quantity`, which still governs grouping.
    /// Absent for automatic sizing and legacy native Tape looks.
    #[serde(default)]
    pub tape_display_full_quantity: Option<CanonicalDecimal>,
    /// Visible-relative native Tape presentation, independent of grouping.
    #[serde(default)]
    pub tape_viewport_scale: Option<crate::wire::tick_bubbles::ViewportBubbleScaleSnapshot>,
    /// The pane shows the tape alone, Bookmap style: the native tape takes
    /// the whole canvas, no candle or candle mark is drawn and time runs
    /// across the full width on the tape's own window. The lane setting
    /// `tape_only`, switched by `layers.visibility.set` as layer `tape_only`.
    #[serde(default)]
    pub tape_only: bool,
    /// Which side the pane's view closes to a rail: `open`, `candles` (tape only)
    /// or `tape` (the candles alone). A reading of `tape_view`, the one state:
    /// dragging the divider to an edge and `orderflow.tape.fold.set` write that.
    #[serde(default)]
    pub tape_fold: crate::wire::tape_fold::TapeFold,
    /// The tape goes away by itself while the market is closed: the asset's
    /// setting, set by `orderflow.tape.market_fold.set`. It never writes `tape_view`.
    #[serde(default = "market_fold_default")]
    pub fold_market_closed: bool,
    /// The market holds the tape away right now. Runtime only; the first print,
    /// the setting, a hand on the rail or a view change releases it.
    #[serde(default)]
    pub tape_fold_held_by_market: bool,
    /// Which view the tape's two switches ask for: `beside`, `candles` (alone)
    /// or `tape` (alone). Set by the pane header's Trail and Tape switches,
    /// Ctrl+Shift+R, Ctrl+Shift+T or `orderflow.tape.view.set`, and by dragging the
    /// divider to an edge.
    #[serde(default)]
    pub tape_view: crate::wire::tape_view_set::TapeView,
    /// Exclude the first recorded 100 ms burst from automatic tape-only
    /// sizing; its factual volume is retained and its drawn radius capped.
    #[serde(default)]
    pub ignore_opening_burst_in_scale: bool,
    /// First recorded native window of each retained UTC day. For daytime
    /// WIN sessions, this identifies the first available burst, not a proven
    /// exchange auction. Empty until executions have been observed.
    #[serde(default)]
    pub recorded_opening_windows_ms: Vec<i64>,
    /// The rungs and size scales the last volume-dots frame was built on;
    /// absent when the pane last drew no dots.
    #[serde(default)]
    pub volume_dots: Option<VolumeDotsSnapshot>,
    /// The asset these bubble settings belong to. Every change made while
    /// it is on screen — the panel, `layers.visibility.set` on `bubbles`,
    /// `bubble_overlap_merge`, `native_tape`, `tape_only` and the flow
    /// pane's `candle_aggression`, `orderflow.tape.opening_scale.set`, and
    /// `orderflow.bubbles.size.set` —
    /// belongs to this asset alone. While its `save_changes` is on it is
    /// saved, reaches every tab showing the asset and is restored whenever
    /// a tab shows it again; off, it stays on the pane it was made on for
    /// the session. Wheeling or dragging the tape's window or width moves
    /// the view only. Absent until the tab binds an asset.
    #[serde(default)]
    pub asset: Option<BubbleAssetSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BubbleDisplayScaleSnapshot {
    pub tape: String,
    pub candle: String,
}

impl Default for BubbleDisplayScaleSnapshot {
    fn default() -> Self {
        Self {
            tape: "1".to_owned(),
            candle: "1".to_owned(),
        }
    }
}

fn market_fold_default() -> bool {
    true
}

impl BubblesStateSnapshot {
    pub fn from_config(
        config: &HeatmapConfig,
        floored_quantity: rust_decimal::Decimal,
        dot_scale: Option<&quantick_orderflow::DotScale>,
        opening_bursts: &[i64],
        asset: Option<BubbleAssetSnapshot>,
        tick_presets: Vec<String>,
    ) -> Self {
        Self {
            tick_bubbles: config.volume_dots.tick_bubbles.map(Into::into),
            display_scale: BubbleDisplayScaleSnapshot {
                tape: config.bubbles.display_scale.tape.to_string(),
                candle: config.bubbles.display_scale.candle.to_string(),
            },
            preset: String::new(),
            tick_presets,
            enabled: config.show_aggressions,
            lane_enabled: config.lane_aggressions_visible(),
            aggression_provenance: AGGRESSION_PROVENANCE.to_owned(),
            floored_quantity: canonical_decimal(floored_quantity),
            overlap_merge: config.volume_dots.enabled,
            native_tape: config.native_tape(),
            depth_time_averaging: config.live_lane.depth_time_averaging,
            forward_book_preview: config.live_lane.forward_book_preview,
            stable_size: config.live_lane.stable_size,
            tape_display_full_quantity: (config.native_tape()
                && config.volume_dots.enabled
                && config.live_lane.stable_size
                && !config.volume_dots.auto_full
                && config.bubbles.viewport_scale.is_none()
                && config.bubbles.size_reference == quantick_orderflow::BubbleSizeReference::Fixed)
                .then(|| config.bubbles.fixed_reference_decimal())
                .flatten()
                .map(canonical_decimal),
            tape_viewport_scale: config.bubbles.viewport_scale.map(Into::into),
            tape_only: config.live_lane.tape_only,
            tape_fold: config.live_lane.view().fold().into(),
            fold_market_closed: config.live_lane.fold_market_closed,
            tape_fold_held_by_market: config.live_lane.market_held(),
            tape_view: config.live_lane.view().into(),
            ignore_opening_burst_in_scale: config.volume_dots.ignore_opening_burst_in_scale,
            recorded_opening_windows_ms: opening_bursts.to_vec(),
            volume_dots: dot_scale.map(Into::into),
            asset,
        }
    }
}

/// What a volume-dots frame was keyed and sized on.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VolumeDotsSnapshot {
    /// The tape's window, in milliseconds.
    pub tape_window_ms: WireU64,
    /// Native ticks per tape level, chosen from the price span of the tape's
    /// own prints.
    pub tape_level_ticks: WireU64,
    /// Native ticks per candle level, chosen from the candle price axis. A
    /// candle dot is its whole bar at one level.
    pub candle_level_ticks: WireU64,
    /// The typed volume-dot reference (`volume_dot_full_quantity`). Native
    /// Tape uses it to group recent prints; stable native Tape with a fixed
    /// display reference draws against `tape_display_full_quantity` instead.
    /// Other volume dots draw at the largest radius at this amount.
    pub volume_dot_full_quantity: CanonicalDecimal,
    /// Each pane sizes its dots relative to its own biggest dot on screen
    /// instead of `volume_dot_full_quantity`. The bubble setting
    /// `volume_dot_auto_full`.
    pub auto_full: bool,
}

impl From<&quantick_orderflow::DotScale> for VolumeDotsSnapshot {
    fn from(scale: &quantick_orderflow::DotScale) -> Self {
        let wire = |value: i64| WireU64::new(u64::try_from(value.max(0)).unwrap_or(0));
        Self {
            tape_window_ms: wire(scale.tape_window_ms),
            tape_level_ticks: wire(scale.tape_level_ticks),
            candle_level_ticks: wire(scale.candle_level_ticks),
            volume_dot_full_quantity: canonical_decimal(scale.volume_dot_full_quantity),
            auto_full: scale.auto_full,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HeatmapSnapshot {
    pub tabs: Vec<TabHeatmapSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabHeatmapSnapshot {
    pub tab_id: WireU64,
    pub panes: Vec<PaneHeatmapSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneHeatmapSnapshot {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    pub engine: AvailabilitySnapshot,
    pub heatmap: Option<HeatmapStateSnapshot>,
}

/// Why the book is missing over some stretches of the chart: one row per reason,
/// sorted by it. The marks on the chart carry no words, so these and their hover
/// are what says so.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BookGapSnapshot {
    /// The stable reason history recorded, such as `sequence_gap`.
    pub reason: String,
    /// The same reason in the words the mark's hover shows.
    pub label: String,
    /// How many stretches of the last published frame carry it.
    pub stretches: u32,
}

/// Each reason among a frame's gaps, once, with how many stretches carry it.
///
/// A gap the native tape repeats in its lead (`GapPrimitive::lead_span`) is
/// a stretch the settled half already carries, painted a second time in the
/// tape's inset: it is not counted again, and its sliding with the lead
/// never moves the scope's revision. The one inset gap no other half carries,
/// the inset beyond a lead stopped at its cap, is counted once.
#[must_use]
pub fn book_gap_rows(
    gaps: &[quantick_orderflow::projection::GapPrimitive],
) -> Vec<BookGapSnapshot> {
    let mut rows = std::collections::BTreeMap::<&str, u32>::new();
    for gap in gaps.iter().filter(|gap| {
        gap.lead_span.is_none() || gap.reason == quantick_orderflow::projection::BOOK_BEYOND_LEAD
    }) {
        *rows.entry(gap.reason.as_str()).or_default() += 1;
    }
    rows.into_iter()
        .map(|(reason, stretches)| BookGapSnapshot {
            reason: reason.to_owned(),
            label: quantick_orderflow::projection::gap_label(reason).to_owned(),
            stretches,
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HeatmapStateSnapshot {
    /// Why the book is missing where the last frame marks a gap, if anywhere.
    #[serde(default)]
    pub gaps: Vec<BookGapSnapshot>,
    /// Where the heat stops, in venue time, while the book goes on arriving: the
    /// tape's window is held short of the clock because no print is coming, and
    /// the book behind this instant is not drawn. Absent otherwise. The status
    /// can read a live book beside it; both are true.
    #[serde(default)]
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub book_held_at_unix_ms: Option<i64>,
    /// Depth heat is drawn over the chart.
    pub visible: bool,
    /// And over the live lane, which is a separate switch.
    pub lane_visible: bool,
    /// How long a resting level stays on the canvas after it leaves the book.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub retention_ms: i64,
    /// The bucket the engine is capturing at. The auto-base logic can move it
    /// with no user action, so it is mirrored rather than assumed.
    pub capture_price_grouping: CanonicalDecimal,
    /// How the captured buckets are merged for display: `native`,
    /// `multiple_<n>` for a fixed multiple of the capture bucket, or
    /// `adaptive_<rows>` — the default — which picks a multiple near that row
    /// count for the visible price window.
    pub display_grouping: String,
    #[schemars(extend("x-unit" = "ratio"))]
    pub opacity: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "ratio"))]
    pub gamma: Option<CanonicalDecimal>,
    pub show_aggressions: bool,
}

impl HeatmapStateSnapshot {
    pub fn from_config(config: &HeatmapConfig, grouping: rust_decimal::Decimal) -> Self {
        Self {
            gaps: Vec::new(),
            book_held_at_unix_ms: None,
            visible: config.depth_visible(),
            lane_visible: config.lane_depth_visible(),
            retention_ms: config.retention_ms,
            capture_price_grouping: canonical_decimal(grouping),
            display_grouping: display_grouping_name(config.display_grouping),
            opacity: canonical_f32(config.opacity, SETTING_DECIMAL_PLACES),
            gamma: canonical_f32(config.gamma, SETTING_DECIMAL_PLACES),
            show_aggressions: config.show_aggressions,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct L2Snapshot {
    pub tabs: Vec<TabL2Snapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabL2Snapshot {
    pub tab_id: WireU64,
    pub panes: Vec<PaneL2Snapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneL2Snapshot {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    pub engine: AvailabilitySnapshot,
    pub book: Option<BookSnapshot>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BookSnapshot {
    /// `disabled`, `connecting`, `buffering`, `syncing`, `live`, `error` — the
    /// capture state, as a code rather than the badge's prose.
    pub status: String,
    /// What these levels are.
    pub provenance: String,
    /// The bucket the levels were captured at.
    pub price_grouping: CanonicalDecimal,
    /// Best bid and ask of the *whole* book, even when they sit outside the
    /// window the ladders below were clipped to.
    pub best_bid: Option<BookLevelSnapshot>,
    pub best_ask: Option<BookLevelSnapshot>,
    /// Distance between the two best prices, when both exist.
    pub spread: Option<CanonicalDecimal>,
    /// Bid levels best-first, descending price.
    #[schemars(length(max = CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE))]
    pub bids: Vec<BookLevelSnapshot>,
    /// Ask levels best-first, ascending price.
    #[schemars(length(max = CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE))]
    pub asks: Vec<BookLevelSnapshot>,
    pub bids_truncated: bool,
    pub asks_truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BookLevelSnapshot {
    pub price: CanonicalDecimal,
    pub quantity: CanonicalDecimal,
}

pub fn level(value: BookLevel) -> BookLevelSnapshot {
    BookLevelSnapshot {
        price: canonical_decimal(value.price()),
        quantity: canonical_decimal(value.quantity()),
    }
}

pub fn display_grouping_name(grouping: DisplayGrouping) -> String {
    match grouping {
        DisplayGrouping::Native => "native".to_owned(),
        DisplayGrouping::Multiple(multiple) => format!("multiple_{multiple}"),
        DisplayGrouping::Adaptive { target_rows } => format!("adaptive_{target_rows}"),
    }
}

/// The wire name of a footprint style. Owned here rather than derived from
/// `Debug`: the vocabulary belongs to the control plane's contract, and a
/// `{:?}` rendering silently republishes every future rename and every new
/// variant as a name no client was told about.
pub const fn footprint_style_name(style: FootprintStyle) -> &'static str {
    match style {
        FootprintStyle::Split => "split",
        FootprintStyle::Ladder => "ladder",
        FootprintStyle::BidAsk => "bid_ask",
        FootprintStyle::Cluster => "cluster",
        FootprintStyle::Auto => "auto",
    }
}

impl BookSnapshot {
    /// Capture the bounded published ladder without consulting an engine.
    pub fn from_ladder(
        status: &quantick_orderflow::engine::CaptureStatus,
        ladder: Option<&quantick_orderflow::engine::BookLadder>,
        grouping: rust_decimal::Decimal,
    ) -> Self {
        let best_bid = ladder.and_then(|ladder| ladder.best_bid).map(level);
        let best_ask = ladder.and_then(|ladder| ladder.best_ask).map(level);
        let bids = ladder.map(|ladder| ladder.bids.as_slice()).unwrap_or(&[]);
        let asks = ladder.map(|ladder| ladder.asks.as_slice()).unwrap_or(&[]);
        BookSnapshot {
            status: status.code().to_owned(),
            provenance: BOOK_PROVENANCE.to_owned(),
            price_grouping: canonical_decimal(grouping),
            spread: ladder
                .and_then(|ladder| ladder.best_bid.zip(ladder.best_ask))
                .map(|(bid, ask)| canonical_decimal(ask.price() - bid.price())),
            best_bid,
            best_ask,
            bids: bids
                .iter()
                .take(CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE)
                .map(|value| level(*value))
                .collect(),
            asks: asks
                .iter()
                .take(CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE)
                .map(|value| level(*value))
                .collect(),
            bids_truncated: bids.len() > CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE,
            asks_truncated: asks.len() > CONTROL_SNAPSHOT_MAX_BOOK_LEVELS_PER_SIDE,
        }
    }
}

/// One pane's order-flow engine as its last published frame reads.
pub trait OrderflowEngine {
    /// The heatmap, bubble and tape setup the engine is drawn with.
    fn config(&self) -> &HeatmapConfig;
    /// The capture state, the clipped ladder, the capture grouping and the gaps
    /// of the frame last painted.
    fn book(
        &self,
    ) -> (
        &CaptureStatus,
        Option<&BookLadder>,
        rust_decimal::Decimal,
        &[quantick_orderflow::projection::GapPrimitive],
    );
    /// The published health counters.
    fn health(&self) -> &OrderflowHealth;
    /// Where the live lane ends, when the tape knows.
    fn live_end_ms(&self) -> Option<i64>;
    /// Where a hold has stopped the heat while the book goes on arriving.
    fn book_held_at_ms(&self) -> Option<i64>;
    /// The bubble layer as the bubble scope reports it.
    fn bubbles(&self) -> BubblesStateSnapshot;
    /// The flow execution's published frame, when one is drawn.
    fn flow_execution(&self) -> Option<FlowExecutionSnapshot>;
}

/// One chart pane as the order-flow scopes read it.
pub trait OrderflowPane {
    /// The pane's stable id.
    fn pane_id(&self) -> u64;
    /// Whether the footprint layer is drawn.
    fn footprint_visible(&self) -> bool;
    /// Whether the pane overrides the window's footprint setup.
    fn footprint_overridden(&self) -> bool;
    /// The footprint setup in force on the pane: its own, else the window's.
    fn footprint_config(&self) -> &FootprintConfig;
    /// The opening-scale rule, as the bubble scope reports it.
    fn opening_scale(&self) -> OpeningScaleSnapshot;
    /// How old the tab's tape is at `now_ms`, `None` on a replay.
    fn tape_age_at(&self, now_ms: i64) -> Option<i64>;
    /// The pane's engine, `None` when the pane has none.
    fn engine(&self) -> Option<&dyn OrderflowEngine>;
}

/// What sees each tab's panel: its id, its asset, its panel with whether the
/// theme offers the flow pane's lights, and the window's folds.
pub type PanelVisit<'a> = dyn FnMut(u64, &str, (&OrderFlowPanel, bool), &AssetFolds) + 'a;

/// One pane with the side it sits on.
pub struct OrderflowPaneEntry<'a> {
    pub side: PaneSideDto,
    pub pane: &'a dyn OrderflowPane,
}

/// The workspace's tabs and panes as the order-flow scopes walk them,
/// reached through the read lend (`OpenTabs<Workspace: OrderflowPort>`).
pub trait OrderflowPort {
    /// Visit every tab in screen order with its panes in the tab's order.
    fn visit_orderflow_tabs(&self, visit: &mut dyn FnMut(u64, &[OrderflowPaneEntry<'_>]));
    /// Visit every tab in screen order with the asset it shows, its order-flow
    /// panel and the window's section folds, whatever was painted.
    fn visit_orderflow_panels(&self, visit: &mut PanelVisit<'_>);
}

/// Dock the order-flow module and its six scopes, each reading the
/// workspace the window lends.
pub fn register<H>(registry: &mut ProjectionRegistry<H>) -> Result<(), ProjectionRegistryError>
where
    H: OpenTabs<Workspace: OrderflowPort> + ?Sized + 'static,
{
    let module_id = ModuleId::new(ORDERFLOW_MODULE_ID).expect("static module ID is valid");
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Order flow".to_owned(),
            description: "The book, the tape, and the layers drawn over them.".to_owned(),
        },
        |app: &H| revision(app.workspace_reads()),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(TAPE_SCOPE_ID).expect("static scope ID is valid"),
        module_id.clone(),
        SCHEMA_VERSION,
        "Tape",
        "Reports how current each pane's tape is, where its live lane ends, and where its aggressor side comes from.",
        &["observe", "observe.orderflow"],
        |app: &H, context| project_tape(app.workspace_reads(), context),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(FOOTPRINT_SCOPE_ID).expect("static scope ID is valid"),
        module_id.clone(),
        SCHEMA_VERSION,
        "Footprint",
        "Reports whether the candle footprint layer is drawn and the setup it is drawn with.",
        &["observe", "observe.orderflow", "observe.chart"],
        |app: &H, context| project_footprint(app.workspace_reads(), context),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(ORDERFLOW_BUBBLES_SCOPE_ID).expect("static scope ID is valid"),
        module_id.clone(),
        SCHEMA_VERSION,
        "Aggression bubbles",
        "Reports whether aggression bubbles are drawn over the chart and the lane, whether they are drawn as Bookmap-style volume dots, and what the display floor keeps off the canvas.",
        &["observe", "observe.orderflow"],
        |app: &H, context| project_bubbles(app.workspace_reads(), context),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(HEATMAP_SCOPE_ID).expect("static scope ID is valid"),
        module_id.clone(),
        SCHEMA_VERSION,
        "Depth heatmap",
        "Reports whether depth heat is drawn, at which capture and display grouping, and with which retention.",
        &["observe", "observe.orderflow"],
        |app: &H, context| project_heatmap(app.workspace_reads(), context),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(L2_SCOPE_ID).expect("static scope ID is valid"),
        module_id.clone(),
        SCHEMA_VERSION,
        "Order book",
        "Reports the published book around the spread: best bid and ask, the clipped ladders, and the capture state.",
        &["observe", "observe.orderflow", "observe.market"],
        |app: &H, context| project_l2(app.workspace_reads(), context),
    )?;
    registry.register_scope(
        SnapshotScopeId::new(SETTINGS_SCOPE_ID).expect("static scope ID is valid"),
        module_id,
        SCHEMA_VERSION,
        "Order-flow settings panel",
        "Reports whether each tab's order-flow settings panel is open and which of its sections the tab's asset keeps open, whether or not the panel was painted.",
        &["observe", "observe.orderflow"],
        |app: &H, context| project_settings(app.workspace_reads(), context),
    )
}

/// Every tab's rows, built from one walk over the port.
fn per_tab<P, T>(app: &P, mut row: impl FnMut(u64, &[OrderflowPaneEntry<'_>]) -> T) -> Vec<T>
where
    P: OrderflowPort + ?Sized,
{
    let mut rows = Vec::new();
    app.visit_orderflow_tabs(&mut |tab_id, panes| rows.push(row(tab_id, panes)));
    rows
}

/// The module's revision key: the setup and the state of the book, not the
/// prices moving through it.
///
/// Book levels change on every depth update and the tape's age changes on
/// every frame. A key holding either would differ at every capture and so
/// would mark nothing — the same reasoning `health.rs` applies to its frame
/// averages. What this tracks is a change a person made or a connection
/// underwent: a layer switched, a grouping changed, a setup edited, the
/// capture state moving between disabled, syncing and live.
fn revision<P: OrderflowPort + ?Sized>(
    app: &P,
) -> (Vec<OrderflowRevisionKey>, Vec<TabSettingsSnapshot>) {
    let engines = per_tab(app, |tab_id, panes| OrderflowRevisionKey {
        tab_id,
        panes: panes
            .iter()
            .map(|entry| {
                let pane = entry.pane;
                PaneOrderflowRevisionKey {
                    pane_id: pane.pane_id(),
                    footprint_visible: pane.footprint_visible(),
                    footprint_overridden: pane.footprint_overridden(),
                    footprint_setup: format!("{:?}", pane.footprint_config()),
                    engine: pane.engine().map(|view| {
                        let (status, _ladder, grouping, gaps) = view.book();
                        EngineRevisionKey::from_config(view.config(), status, grouping)
                            .with_book(gaps, view.book_held_at_ms())
                    }),
                }
            })
            .collect(),
    });
    (engines, settings_rows(app))
}

fn settings_rows<P: OrderflowPort + ?Sized>(app: &P) -> Vec<TabSettingsSnapshot> {
    let mut rows = Vec::new();
    app.visit_orderflow_panels(&mut |tab_id, asset, panel, folds| {
        rows.push(TabSettingsSnapshot::read(
            WireU64::new(tab_id),
            asset,
            panel,
            folds,
        ));
    });
    rows
}

fn project_settings<P: OrderflowPort + ?Sized>(
    app: &P,
    _context: CaptureContext,
) -> SettingsSnapshot {
    SettingsSnapshot {
        tabs: settings_rows(app),
    }
}

fn project_tape<P: OrderflowPort + ?Sized>(app: &P, context: CaptureContext) -> TapeSnapshot {
    TapeSnapshot {
        tabs: per_tab(app, |tab_id, panes| TabTapeSnapshot {
            tab_id: WireU64::new(tab_id),
            panes: panes
                .iter()
                .map(|entry| PaneTapeSnapshot {
                    pane_id: WireU64::new(entry.pane.pane_id()),
                    side: entry.side,
                    engine: engine_availability(entry.pane),
                    tape: entry
                        .pane
                        .engine()
                        .map(|view| tape_state(entry.pane, view, context)),
                })
                .collect(),
        }),
    }
}

fn tape_state(
    pane: &dyn OrderflowPane,
    view: &dyn OrderflowEngine,
    context: CaptureContext,
) -> TapeStateSnapshot {
    TapeStateSnapshot::from_published(
        view.config(),
        view.health(),
        // Measured against the instant the capture was taken, which is the
        // only clock an age can be read off. Handing the newest event in as
        // "now" would compare it with itself and answer zero forever.
        pane.tape_age_at(context.captured_at_unix_ms),
        view.live_end_ms(),
    )
}

fn project_footprint<P: OrderflowPort + ?Sized>(
    app: &P,
    _context: CaptureContext,
) -> FootprintSnapshot {
    FootprintSnapshot {
        tabs: per_tab(app, |tab_id, panes| TabFootprintSnapshot {
            tab_id: WireU64::new(tab_id),
            panes: panes
                .iter()
                .map(|entry| PaneFootprintSnapshot {
                    pane_id: WireU64::new(entry.pane.pane_id()),
                    side: entry.side,
                    visible: entry.pane.footprint_visible(),
                    overridden: entry.pane.footprint_overridden(),
                    setup: entry.pane.footprint_config().into(),
                })
                .collect(),
        }),
    }
}

fn project_bubbles<P: OrderflowPort + ?Sized>(
    app: &P,
    _context: CaptureContext,
) -> BubblesSnapshot {
    BubblesSnapshot {
        tabs: per_tab(app, |tab_id, panes| TabBubblesSnapshot {
            tab_id: WireU64::new(tab_id),
            panes: panes
                .iter()
                .map(|entry| PaneBubblesSnapshot {
                    opening_scale: entry.pane.opening_scale(),
                    flow_execution: entry
                        .pane
                        .engine()
                        .and_then(OrderflowEngine::flow_execution),
                    pane_id: WireU64::new(entry.pane.pane_id()),
                    side: entry.side,
                    engine: engine_availability(entry.pane),
                    bubbles: entry.pane.engine().map(OrderflowEngine::bubbles),
                })
                .collect(),
        }),
    }
}

fn project_heatmap<P: OrderflowPort + ?Sized>(
    app: &P,
    _context: CaptureContext,
) -> HeatmapSnapshot {
    HeatmapSnapshot {
        tabs: per_tab(app, |tab_id, panes| TabHeatmapSnapshot {
            tab_id: WireU64::new(tab_id),
            panes: panes
                .iter()
                .map(|entry| PaneHeatmapSnapshot {
                    pane_id: WireU64::new(entry.pane.pane_id()),
                    side: entry.side,
                    engine: engine_availability(entry.pane),
                    heatmap: entry.pane.engine().map(heatmap_state),
                })
                .collect(),
        }),
    }
}

fn heatmap_state(view: &dyn OrderflowEngine) -> HeatmapStateSnapshot {
    let (_status, _ladder, grouping, gaps) = view.book();
    HeatmapStateSnapshot {
        gaps: book_gap_rows(gaps),
        book_held_at_unix_ms: view.book_held_at_ms(),
        ..HeatmapStateSnapshot::from_config(view.config(), grouping)
    }
}

fn project_l2<P: OrderflowPort + ?Sized>(app: &P, _context: CaptureContext) -> L2Snapshot {
    L2Snapshot {
        tabs: per_tab(app, |tab_id, panes| TabL2Snapshot {
            tab_id: WireU64::new(tab_id),
            panes: panes
                .iter()
                .map(|entry| PaneL2Snapshot {
                    pane_id: WireU64::new(entry.pane.pane_id()),
                    side: entry.side,
                    engine: engine_availability(entry.pane),
                    book: entry.pane.engine().map(book_snapshot),
                })
                .collect(),
        }),
    }
}

fn book_snapshot(view: &dyn OrderflowEngine) -> BookSnapshot {
    let (status, ladder, grouping, _gaps) = view.book();
    BookSnapshot::from_ladder(status, ladder, grouping)
}

/// Whether this pane has an order-flow engine at all. A pane without one
/// reports the absence with a reason rather than an empty book, which would
/// read as "the venue is quoting nothing".
fn engine_availability(pane: &dyn OrderflowPane) -> AvailabilitySnapshot {
    if pane.engine().is_some() {
        available()
    } else {
        unavailable(NO_ENGINE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_orderflow::projection::GapPrimitive;
    use quantick_stores::ui_state::PanelSection;
    use std::cell::Cell;

    /// One tab with one pane, on the facts these tests move.
    #[derive(Default)]
    struct Fake {
        config: HeatmapConfig,
        status: Option<CaptureStatus>,
        footprint: FootprintConfig,
        gaps: Vec<GapPrimitive>,
        held: Cell<Option<i64>>,
        panel: OrderFlowPanel,
        folds: AssetFolds,
    }

    impl OrderflowEngine for Fake {
        fn config(&self) -> &HeatmapConfig {
            &self.config
        }
        fn book(
            &self,
        ) -> (
            &CaptureStatus,
            Option<&BookLadder>,
            rust_decimal::Decimal,
            &[GapPrimitive],
        ) {
            let status = self.status.as_ref().expect("the fake has a status");
            (status, None, rust_decimal::Decimal::ONE, &self.gaps)
        }
        fn health(&self) -> &OrderflowHealth {
            unreachable!("the revision and these scopes read no health")
        }
        fn live_end_ms(&self) -> Option<i64> {
            None
        }
        fn book_held_at_ms(&self) -> Option<i64> {
            self.held.get()
        }
        fn bubbles(&self) -> BubblesStateSnapshot {
            unreachable!("the revision and these scopes read no bubbles")
        }
        fn flow_execution(&self) -> Option<FlowExecutionSnapshot> {
            None
        }
    }

    impl OrderflowPane for Fake {
        fn pane_id(&self) -> u64 {
            7
        }
        fn footprint_visible(&self) -> bool {
            false
        }
        fn footprint_overridden(&self) -> bool {
            false
        }
        fn footprint_config(&self) -> &FootprintConfig {
            &self.footprint
        }
        fn opening_scale(&self) -> OpeningScaleSnapshot {
            unreachable!("the revision and these scopes read no opening scale")
        }
        fn tape_age_at(&self, _now_ms: i64) -> Option<i64> {
            None
        }
        fn engine(&self) -> Option<&dyn OrderflowEngine> {
            Some(self)
        }
    }

    impl OrderflowPort for Fake {
        fn visit_orderflow_tabs(&self, visit: &mut dyn FnMut(u64, &[OrderflowPaneEntry<'_>])) {
            let side = PaneSideDto::Flow;
            visit(1, &[OrderflowPaneEntry { side, pane: self }]);
        }
        fn visit_orderflow_panels(&self, visit: &mut PanelVisit<'_>) {
            visit(1, "WIN", (&self.panel, true), &self.folds);
        }
    }

    fn fake() -> Fake {
        Fake {
            status: Some(CaptureStatus::Connecting),
            ..Fake::default()
        }
    }

    #[test]
    fn the_revision_moves_with_the_books_gaps_and_a_held_book() {
        let mut port = fake();
        let before = revision(&port);
        assert!(before == revision(&port));
        port.gaps.push(GapPrimitive {
            from_generation: None,
            to_generation: None,
            x0: 0.0,
            x1: 0.1,
            reason: "sequence_gap".to_owned(),
            lead_span: None,
        });
        let gapped = revision(&port);
        assert!(gapped != before, "a gap the heatmap scope reports");
        port.held.set(Some(5_000));
        assert!(revision(&port) != gapped, "a book held");
    }

    #[test]
    fn the_settings_scope_reads_the_tab_and_the_revision_moves_with_it() {
        let mut port = fake();
        let before = revision(&port);
        port.panel.open_on(None);
        port.folds.set("WIN", PanelSection::L2, false);
        assert!(revision(&port) != before);
        let rows = settings_rows(&port);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].asset, "WIN");
        assert!(rows[0].open && !rows[0].l2_open && rows[0].bubbles_open);
    }

    #[test]
    fn the_heatmap_scope_carries_the_book_held() {
        let port = fake();
        assert_eq!(heatmap_state(&port).book_held_at_unix_ms, None);
        port.held.set(Some(5_000));
        assert_eq!(heatmap_state(&port).book_held_at_unix_ms, Some(5_000));
    }
}

#[cfg(test)]
mod book_gap_tests {
    use super::book_gap_rows;
    use quantick_orderflow::projection::GapPrimitive;

    fn gap(reason: &str) -> GapPrimitive {
        GapPrimitive {
            from_generation: None,
            to_generation: None,
            x0: 0.0,
            x1: 0.1,
            reason: reason.to_owned(),
            lead_span: None,
        }
    }

    /// The reasons the marks no longer write: sorted, counted and in the words
    /// the hover uses, so a script reads what a hand reads.
    #[test]
    fn a_frames_gaps_read_back_as_one_row_per_reason() {
        let rows = book_gap_rows(&[
            gap("sequence_gap"),
            gap("capture_disabled"),
            gap("sequence_gap"),
        ]);
        let read: Vec<_> = rows
            .iter()
            .map(|row| (row.reason.as_str(), row.label.as_str(), row.stretches))
            .collect();
        assert_eq!(
            read,
            [
                ("capture_disabled", "L2 capture disabled", 1),
                ("sequence_gap", "L2 sequence gap \u{b7} resynchronizing", 2),
            ]
        );
        assert!(book_gap_rows(&[]).is_empty());
    }

    /// The tape's lead repaints a settled gap in its inset; the scope still
    /// reports the one stretch the history holds.
    #[test]
    fn a_gap_repeated_in_the_tapes_lead_is_one_stretch() {
        let settled = gap("sequence_gap");
        let lead = GapPrimitive {
            x0: 0.5,
            x1: 0.5,
            lead_span: Some((-0.2, -0.1)),
            ..settled.clone()
        };
        let rows = book_gap_rows(&[settled.clone(), lead]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].stretches, 1);
        assert_eq!(
            rows,
            book_gap_rows(&[settled]),
            "the lead never moves the key"
        );
    }

    /// The inset beyond a capped lead is no repeat: a script reads it as the
    /// hand sees it.
    #[test]
    fn the_inset_beyond_a_capped_lead_is_reported() {
        let beyond = GapPrimitive {
            x0: 0.5,
            x1: 0.5,
            lead_span: Some((f64::NEG_INFINITY, -8.0)),
            ..gap(quantick_orderflow::projection::BOOK_BEYOND_LEAD)
        };
        let rows = book_gap_rows(&[beyond]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "L2 not read this far from the window");
    }
}

#[cfg(test)]
mod tape_size_tests {
    use super::*;
    use quantick_orderflow::BubbleSizeReference;
    use rust_decimal::Decimal;

    #[test]
    fn fixed_native_display_reference_is_observable_without_relabeling_grouping() {
        let mut config = HeatmapConfig::default();
        config.live_lane.tape_only = true;
        config.live_lane.stable_size = true;
        config.volume_dots.enabled = true;
        config.volume_dots.auto_full = false;
        config.volume_dots.full_quantity = 1.0;
        config.bubbles.size_reference = BubbleSizeReference::Fixed;
        config.bubbles.size_reference_quantity = 8.0;
        let snapshot = |config: &HeatmapConfig| {
            BubblesStateSnapshot::from_config(config, Decimal::ZERO, None, &[], None, Vec::new())
        };
        assert_eq!(
            snapshot(&config).tape_display_full_quantity,
            Some(canonical_decimal(Decimal::from(8)))
        );
        assert_eq!(config.volume_dots.full_quantity, 1.0);
        let fixed = config.clone();
        for legacy in 0..5 {
            let mut config = fixed.clone();
            match legacy {
                0 => config.live_lane.stable_size = false,
                1 => config.volume_dots.auto_full = true,
                2 => config.bubbles.size_reference = BubbleSizeReference::VisibleP99,
                3 => config.volume_dots.enabled = false,
                _ => {
                    config.bubbles.viewport_scale = Some(quantick_orderflow::ViewportBubbleScale {
                        x_units_per_pixel: 200.0,
                        price_units_per_pixel: 1.0,
                    })
                }
            }
            assert_eq!(snapshot(&config).tape_display_full_quantity, None);
        }
    }
}

#[cfg(test)]
#[path = "orderflow/tests/revision_key.rs"]
mod revision_key_tests;
