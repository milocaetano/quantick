//! Sanitized runtime configuration for the order-book heatmap.

use rust_decimal::Decimal;

mod bubble_colors;
mod bubble_display_scale;
pub use bubble_colors::{BubbleColors, BubbleEdge, BubbleRing};
mod bubbles;
pub use bubble_display_scale::{
    BubbleDisplayScale, BubbleScaleTarget, DEFAULT_BUBBLE_DISPLAY_SCALE, MAX_BUBBLE_DISPLAY_SCALE,
    MIN_BUBBLE_DISPLAY_SCALE, admitted_bubble_display_scale, sane_bubble_display_scale,
};
pub mod crown;
pub mod dressing;
mod exact;
pub mod labels;
mod lane;
mod lane_fold;
mod lane_view;
pub mod legend;
mod palette;
pub mod theme;
mod tick_bubbles;
mod viewport_bubbles;
pub use tick_bubbles::{TickBubbleStyle, TickLook, TickReferenceMode, TickTuning};
pub use viewport_bubbles::ViewportBubbleScale;

pub use bubbles::{
    BubbleRenderMode, BubbleSizeReference, BubbleStyle, ConsumptionMark, DEFAULT_BUBBLE_MAX_RADIUS,
    DEFAULT_BUBBLE_MIN_RADIUS, DEFAULT_BUBBLE_OPACITY, DEFAULT_DETAIL_MIN_RADIUS,
    DEFAULT_FRONT_LENGTH_SCALE, DEFAULT_LABEL_MIN_RADIUS, DEFAULT_LABEL_MIN_RADIUS_SHARE,
    DEFAULT_READABLE_MIN_RADIUS, DEFAULT_SPHERE_HIGHLIGHT, DEFAULT_SPHERE_SHADING, GOLDEN_ANGLE,
    INV_PHI, INV_PHI_2, INV_PHI_3, MAX_BUBBLE_MAX_RADIUS, MAX_BUBBLE_MIN_RADIUS,
    MAX_READABLE_MIN_RADIUS, MIN_BUBBLE_MAX_RADIUS, PHI, bubble_halo_padding,
    bubble_impact_ring_padding, bubble_radius, side_offset_y,
};
pub use lane::{
    CANDLE_DOT_RADIUS_SHARE, DEFAULT_LIVE_LANE_RADIUS_SCALE, DEFAULT_LIVE_LANE_SHARE,
    DEFAULT_LIVE_LANE_ZOOM, DOT_TAPE_WINDOW_MS, LANE_WINDOW_PRESETS_MS, LaneWindow, LiveLaneStyle,
    MAX_LIVE_LANE_RADIUS_SCALE, MAX_LIVE_LANE_SHARE, MAX_LIVE_LANE_WINDOW_MS, MAX_LIVE_LANE_ZOOM,
    MIN_LIVE_LANE_RADIUS_SCALE, MIN_LIVE_LANE_SHARE, MIN_LIVE_LANE_WIDTH_PX,
    MIN_LIVE_LANE_WINDOW_MS, MIN_LIVE_LANE_ZOOM, format_window_ms, lane_lag_label, lane_time_ticks,
    lane_window_label, lane_window_options, lane_window_pick, same_lane_window,
};
pub use lane_fold::{
    FoldRail, LANE_FOLD_AT_PX, LANE_FOLD_HIT_PX, LANE_FOLD_RAIL_PX, LaneDividerDrag, LaneFold,
    MarketHold, OldTapeFold,
};
pub use lane_view::{LaneSide, LaneView};

/// Contracts a volume dot holds at the largest radius, by default: a dot
/// sums many prints, so it is drawn on a scale of its own, not on the
/// prints' `size_reference_quantity`.
pub const DEFAULT_VOLUME_DOT_FULL_QUANTITY: f64 = 20_000.0;

const MIN_VOLUME_DOT_FULL_QUANTITY: f64 = 1.0;

const MAX_VOLUME_DOT_FULL_QUANTITY: f64 = 10_000_000.0;

/// Volume dots: whether bubbles are drawn as dots, and how many contracts a
/// dot holds at the largest radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeDotStyle {
    /// Optional shaded spheres over tick candles; never alters native tape sizing.
    pub tick_bubbles: Option<TickBubbleStyle>,
    /// Bubbles are drawn as volume dots (layer `bubble_overlap_merge`, preset key `overlap_merge`).
    pub enabled: bool,
    /// Contracts a dot holds at the largest radius; area is proportional to
    /// quantity below it (preset key `volume_dot_full_quantity`).
    pub full_quantity: f64,
    /// Each pane sizes its dots against its own biggest dot on screen
    /// instead of `full_quantity`, so the biggest is always full size and the
    /// rest differ. The preset key `volume_dot_auto_full`.
    pub auto_full: bool,
    /// Ignore the first recorded 100 ms burst per UTC date in the optional
    /// tape's automatic size reference. Executions remain visible and factual;
    /// an oversized opening-containing dot is capped at the full radius.
    pub ignore_opening_burst_in_scale: bool,
}

impl Default for VolumeDotStyle {
    fn default() -> Self {
        Self {
            tick_bubbles: None,
            enabled: false,
            full_quantity: DEFAULT_VOLUME_DOT_FULL_QUANTITY,
            auto_full: true,
            ignore_opening_burst_in_scale: false,
        }
    }
}

/// A dot's full-size quantity kept to `1..=10_000_000`, the default when it
/// is not a number.
#[must_use]
pub fn sane_volume_dot_full_quantity(quantity: f64) -> f64 {
    if quantity.is_finite() {
        quantity.clamp(MIN_VOLUME_DOT_FULL_QUANTITY, MAX_VOLUME_DOT_FULL_QUANTITY)
    } else {
        DEFAULT_VOLUME_DOT_FULL_QUANTITY
    }
}

pub const MIN_RETENTION_MS: i64 = 1_000;
pub const MAX_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
/// Default history window: thirty minutes, so the visible past keeps its
/// story — where a wall lived, when it was eaten and when it was pulled.
pub const DEFAULT_RETENTION_MS: i64 = 30 * 60 * 1_000;
/// Default number of price rows requested by adaptive visual grouping.
/// Thin rows are the Bookmap look: aggregating too much sums liquidity until
/// every band saturates into one yellow wall.
pub const DEFAULT_ADAPTIVE_ROWS: u32 = 128;
pub const MIN_ADAPTIVE_ROWS: u32 = 16;
pub const MAX_ADAPTIVE_ROWS: u32 = 2_000;
pub const MAX_DISPLAY_GROUP_MULTIPLE: u32 = 1_000_000;
pub const DEFAULT_BUBBLE_CLUSTER_MS: i64 = 200;
pub const MAX_BUBBLE_CLUSTER_MS: i64 = 2_000;
/// Default window over which prints too small to read are folded together.
pub const DEFAULT_BUBBLE_DUST_MERGE_MS: i64 = 1_500;
pub const MAX_BUBBLE_DUST_MERGE_MS: i64 = 30_000;
/// Widest regional fold accepted, in visual price rows per region.
pub const MAX_BUBBLE_REGION_ROWS: u32 = 64;
/// Default temporal window of one regional fold.
pub const DEFAULT_BUBBLE_REGION_MS: i64 = 1_000;
pub const MAX_BUBBLE_REGION_MS: i64 = 10_000;
/// Default distance accepted when correlating a depth reduction and aggression.
pub const DEFAULT_LIQUIDITY_CORRELATION_MS: i64 = 250;
pub const MAX_LIQUIDITY_CORRELATION_MS: i64 = 10_000;

/// Renderer-only price grouping layered over the exact capture buckets.
///
/// Changing this setting never asks [`LiquidityHistory`](super::history::LiquidityHistory)
/// to reinterpret or reset retained history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayGrouping {
    /// Render each captured base bucket independently.
    Native,
    /// Combine this many adjacent base buckets.
    Multiple(u32),
    /// Choose an integer base-bucket multiple near the requested row count.
    Adaptive {
        /// Approximate number of rows across the visible price window.
        target_rows: u32,
    },
}

impl Default for DisplayGrouping {
    fn default() -> Self {
        Self::Adaptive {
            target_rows: DEFAULT_ADAPTIVE_ROWS,
        }
    }
}

impl DisplayGrouping {
    /// The words the settings picker names this grouping by.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Native => "Native \u{b7} 1\u{d7}".to_owned(),
            Self::Multiple(multiple) => format!("Range \u{b7} {multiple}\u{d7}"),
            Self::Adaptive { target_rows } => format!("Auto \u{b7} {target_rows} rows"),
        }
    }

    fn sanitized(self) -> Self {
        match self {
            Self::Native => Self::Native,
            Self::Multiple(multiple) => {
                Self::Multiple(multiple.clamp(1, MAX_DISPLAY_GROUP_MULTIPLE))
            }
            Self::Adaptive { target_rows: 0 } => Self::default(),
            Self::Adaptive { target_rows } => Self::Adaptive {
                target_rows: target_rows.clamp(MIN_ADAPTIVE_ROWS, MAX_ADAPTIVE_ROWS),
            },
        }
    }
}

/// Visual palette selected by the renderer.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum HeatmapTheme {
    /// Dark Bookmap-inspired palette.
    #[default]
    Bookmap,
    /// Higher luminance separation for difficult displays.
    HighContrast,
    /// Palette that avoids relying on red/green discrimination.
    ColorBlind,
}

/// How displayed liquidity is normalized before applying the colour ramp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntensityMode {
    /// Use the 99th percentile of positive quantities visible in this frame.
    VisibleP99,
    /// Use an explicit quantity as full intensity.
    Fixed(Decimal),
}

impl IntensityMode {
    fn sanitized(self) -> Self {
        match self {
            Self::Fixed(maximum) if maximum > Decimal::ZERO => Self::Fixed(maximum),
            Self::Fixed(_) | Self::VisibleP99 => Self::VisibleP99,
        }
    }
}

fn finite_clamp(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback.clamp(low, high)
    }
}

/// Settings shared by history retention and the pure projection layer.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapConfig {
    /// Whether L2 depth capture is running.
    ///
    /// A data concern, not a visual one: hiding the map never punches a hole in the recording.
    pub enabled: bool,
    /// Maximum age retained in memory, measured in exchange milliseconds.
    pub retention_ms: i64,
    /// Exact price width of one displayed bucket.
    ///
    /// This is the capture/RLE base resolution. Visual grouping is configured
    /// independently with [`display_grouping`](Self::display_grouping).
    pub price_grouping: Decimal,
    /// Renderer-only grouping of captured base buckets.
    pub display_grouping: DisplayGrouping,
    /// Maximum alpha contributed by the heatmap.
    pub opacity: f32,
    /// Colour-curve exponent. Values below one make quieter liquidity visible.
    pub gamma: f32,
    /// Whether aggressive executions are retained and projected.
    ///
    /// Needs only the trade stream, never L2 capture; hiding never discards history.
    pub show_aggressions: bool,
    /// Whether a non-layer surface reads the projection this frame (the live strip, the
    /// live lane's marks). Not a user setting and never persisted: the pane states
    /// that demand here every frame, so the field has no second owner.
    pub projection_demand: bool,
    /// Temporal window used to cluster compatible aggressive prints.
    ///
    /// Zero keeps raw, one-trade-per-bubble projection.
    pub bubble_cluster_ms: i64,
    /// Temporal window over which prints too small to read are folded into one
    /// bubble per visual price range.
    /// Zero draws every cluster. The threshold is not a setting: it is the quantity that
    /// lands on [`BubbleStyle::readable_min_radius`], so it moves with the radius range.
    pub bubble_dust_merge_ms: i64,
    /// Height of one aggression region, in adjacent visual price rows.
    ///
    /// One (the default) keeps per-row marks. Above one, same-side clusters in regions
    /// `bubble_region_rows` rows tall fold into one bubble per region within
    /// [`bubble_region_ms`](Self::bubble_region_ms), placed at the volume-weighted price.
    /// Folding runs after evidence association and sums exact quantities, so nothing is
    /// dropped or re-attributed.
    pub bubble_region_rows: u32,
    /// Temporal window of one regional fold, anchored at its first cluster.
    ///
    /// Only read when [`bubble_region_rows`](Self::bubble_region_rows) is above one.
    pub bubble_region_ms: i64,
    /// Whether the prints of a closed bar are summarized into one bubble per
    /// visual price range, with buy and sell shown as sectors of a pie.
    /// Off by default. Prints in the live lane are never summarized.
    pub bubble_candle_summary: bool,
    /// Whether bubbles are drawn as Bookmap-style volume dots, and how big.
    /// Off by default. On, every print lands in the dot keyed by its bar, a window of
    /// market time anchored at exchange epoch 0 and a price level of whole native ticks
    /// anchored at price zero; both sides share the dot, drawn as a pie. The key is
    /// market data, so a closed window keeps its dot through every roll, pan and refit;
    /// only a zoom across a ladder step (`DOT_WINDOW_LADDER_MS`, `DOT_LEVEL_LADDER_TICKS`)
    /// picks another. The dust merge, regional fold, closed-bar summary and mark budget
    /// do not run; the [`BubbleStyle::min_quantity`] floor does.
    pub volume_dots: VolumeDotStyle,
    /// Everything else the aggression-bubble panel owns: geometry, colour, consumption
    /// marks and labels.
    pub bubbles: BubbleStyle,
    /// How the reserved band right of the forming bar is drawn and clustered.
    pub live_lane: LiveLaneStyle,
    /// Whether the depth map is drawn at all — the toolbar's book-heatmap
    /// switch, and the master of the `show_*` flags under it.
    /// Display-only: L2 capture keeps running, so switching the map back on repaints the
    /// past it kept recording. With it off the projection builds no depth primitives.
    pub show_depth: bool,
    /// Whether the resting-liquidity heat cells are drawn, under the master switch
    /// [`show_depth`](Self::show_depth).
    /// Display-only; each `show_*` flag matches one legend entry.
    pub show_liquidity: bool,
    /// Whether buy-side aggression bubbles are drawn. Refines
    /// [`show_aggressions`](Self::show_aggressions), the layer's master switch.
    pub show_buy_aggressions: bool,
    /// Whether sell-side aggression bubbles are drawn. See
    /// [`show_buy_aggressions`](Self::show_buy_aggressions).
    pub show_sell_aggressions: bool,
    /// Whether reductions with compatible aggression evidence draw their
    /// depletion markers.
    pub show_aligned_depletion: bool,
    /// Whether depth-only (unattributed) reductions draw their markers and
    /// fading withdrawal tails.
    pub show_unattributed_reductions: bool,
    /// Whether L2 coverage gaps draw their boundary marks.
    pub show_gaps: bool,
    /// Smallest reduction fraction whose *unattributed* (depth-only) marker is
    /// displayed: a busy book shrinks buckets by >10% constantly. Aggression-aligned
    /// reductions always display. Display-only: runs and transitions stay complete.
    pub min_unattributed_reduction: f32,
    /// Smallest unattributed pull as a share of the visible full-intensity
    /// liquidity reference (P99): a 50% pull of a tiny level is noise, of a wall the
    /// story. Display-only.
    pub min_unattributed_pull_share: f32,
    /// Maximum temporal distance for compatible aggression evidence.
    pub liquidity_correlation_ms: i64,
    /// Whether the renderer should show its visual legend.
    pub show_legend: bool,
    /// Retired with the book's badge: nothing reads it. Kept so a stored asset
    /// written while it was a setting still parses.
    pub show_status_badge: bool,
    pub palette: theme::PaletteChoice,
    /// Maximum number of closed RLE runs retained. Active levels are separate.
    pub max_history_runs: usize,
    /// Approximate byte budget for closed runs and aggressions.
    pub max_history_bytes: usize,
    /// Maximum number of aggressive executions retained.
    pub max_aggressions: usize,
    /// Maximum number of renderable heatmap cells returned by one projection.
    /// Also caps the liquidity-event primitives (a shared safety budget).
    pub max_visible_cells: usize,
    /// Maximum number of aggression primitives returned by one projection.
    pub max_aggression_primitives: usize,
    pub intensity_mode: IntensityMode,
}

impl Default for HeatmapConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_ms: DEFAULT_RETENTION_MS,
            price_grouping: Decimal::new(1, 2),
            display_grouping: DisplayGrouping::default(),
            opacity: 0.9,
            // Above one so quiet liquidity sinks into the dark canvas and only
            // real walls glow; below one paints a dense book edge-to-edge.
            gamma: 1.8,
            show_aggressions: false,
            projection_demand: false,
            bubble_cluster_ms: DEFAULT_BUBBLE_CLUSTER_MS,
            bubble_dust_merge_ms: DEFAULT_BUBBLE_DUST_MERGE_MS,
            bubble_region_rows: 1,
            bubble_region_ms: DEFAULT_BUBBLE_REGION_MS,
            bubble_candle_summary: false,
            volume_dots: VolumeDotStyle::default(),
            bubbles: BubbleStyle::default(),
            live_lane: LiveLaneStyle::default(),
            show_depth: true,
            show_liquidity: true,
            show_buy_aggressions: true,
            show_sell_aggressions: true,
            show_aligned_depletion: true,
            show_unattributed_reductions: true,
            show_gaps: true,
            min_unattributed_reduction: 0.5,
            min_unattributed_pull_share: 0.25,
            liquidity_correlation_ms: DEFAULT_LIQUIDITY_CORRELATION_MS,
            show_legend: true,
            show_status_badge: true,
            palette: theme::PaletteChoice::Inherited,
            max_history_runs: 500_000,
            max_history_bytes: 64 * 1024 * 1024,
            max_aggressions: 100_000,
            max_visible_cells: 12_000,
            max_aggression_primitives: 700,
            intensity_mode: IntensityMode::VisibleP99,
        }
    }
}

impl HeatmapConfig {
    /// How the tape's window is decided: the lane's own setting. With volume
    /// dots on, automatic no longer follows the bars, so the tape never
    /// rescales when a bar closes: it is [`DOT_TAPE_WINDOW_MS`] divided by
    /// the lane's zoom, which the time-axis gesture still edits. A pinned window is kept.
    #[must_use]
    pub fn lane_window(&self) -> LaneWindow {
        match self.live_lane.window {
            LaneWindow::Auto { zoom } if self.volume_dots.enabled => {
                let mut window = LaneWindow::Fixed {
                    ms: DOT_TAPE_WINDOW_MS,
                };
                window.zoom_by(zoom);
                window
            }
            window => window,
        }
    }

    /// Zoom the tape's time window by `factor` (`> 1` shows less market
    /// time). With volume dots on, an automatic window is first pinned at
    /// what it resolves to, so a squeeze goes past the automatic zoom's floor
    /// up to [`MAX_LIVE_LANE_WINDOW_MS`]; otherwise the gesture speaks the
    /// window's own language ([`LaneWindow::zoom_by`]).
    pub fn zoom_lane_window(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        if self.volume_dots.enabled {
            self.live_lane.window = self.lane_window();
        }
        self.live_lane.window.zoom_by(factor);
    }

    /// The tape's window in exchange milliseconds, against the bars' typical
    /// duration `reference_ms`. See [`Self::lane_window`].
    #[must_use]
    pub fn lane_window_ms(&self, reference_ms: i64) -> i64 {
        self.lane_window().resolve_ms(reference_ms)
    }

    /// Whether the depth map has both something recorded and permission to
    /// draw it. Everything the depth layer projects hangs off this.
    #[must_use]
    pub fn depth_visible(&self) -> bool {
        self.enabled && self.show_depth
    }

    /// Whether the tape is on the canvas at all ([`LiveLaneStyle::enabled`]).
    #[must_use]
    pub fn lane_enabled(&self) -> bool {
        self.live_lane.enabled
    }

    /// Whether the depth map is *switched on* for the tape.
    ///
    /// Capture still gates it, but the display choice is the lane's own
    /// ([`LiveLaneStyle::show_depth`]), never the chart's.
    /// Deliberately blind to [`lane_enabled`](Self::lane_enabled), so switching the tape
    /// off and on returns the same tape; what reaches the canvas is
    /// [`lane_depth_drawn`](Self::lane_depth_drawn).
    #[must_use]
    pub fn lane_depth_visible(&self) -> bool {
        self.enabled && self.live_lane.show_depth
    }

    /// Whether aggression bubbles are *switched on* for the tape. No capture
    /// gate: the bubbles are built from the trade stream the chart already
    /// consumes. Same blindness to the tape's own switch as
    /// [`lane_depth_visible`](Self::lane_depth_visible).
    #[must_use]
    pub fn lane_aggressions_visible(&self) -> bool {
        self.live_lane.show_aggressions
    }

    /// Whether the depth map actually reaches the tape: switched on, and there
    /// is a tape to reach.
    #[must_use]
    pub fn lane_depth_drawn(&self) -> bool {
        self.lane_enabled() && self.lane_depth_visible()
    }

    /// Whether the bubbles actually reach the tape. See
    /// [`lane_depth_drawn`](Self::lane_depth_drawn).
    #[must_use]
    pub fn lane_aggressions_drawn(&self) -> bool {
        self.lane_enabled() && self.lane_aggressions_visible()
    }

    /// Whether the pane shows the tape alone ([`LiveLaneStyle::tape_only`]):
    /// asked for, and there is a tape to show. Presentation only: the full
    /// width, the hidden candles and their marks.
    #[must_use]
    pub fn tape_only(&self) -> bool {
        self.lane_enabled() && self.live_lane.tape_only
    }

    /// Whether the pane shows the tape alone this frame: [`Self::tape_only`], or a
    /// drag past the candles' threshold, which writes it only at the release.
    #[must_use]
    pub fn shows_tape_alone(&self) -> bool {
        self.live_lane.shown_view() == LaneView::TapeOnly
    }

    /// Whether the tape on the canvas is the native tape (execution coordinates, market
    /// clock, whole window, price axis fitted by its prints). Every processing site asks
    /// this, never [`tape_only`](Self::tape_only). Tape only always draws it; beside the
    /// candles only with volume dots on ([`LiveLaneStyle::native_tape`]).
    #[must_use]
    pub fn native_tape(&self) -> bool {
        self.lane_enabled()
            && (self.live_lane.tape_only
                || (self.live_lane.native_tape && self.volume_dots.enabled))
    }

    /// Whether the pane draws a print on the frame it arrives, before the
    /// worker publishes it: a native tape of volume dots.
    #[must_use]
    pub fn immediate_tape(&self) -> bool {
        self.native_tape() && self.volume_dots.enabled
    }

    /// Leave the tape's opening burst out of its dot scale, or put it back. Returns
    /// whether that changed anything.
    pub fn set_ignore_opening_burst_in_scale(&mut self, enabled: bool) -> bool {
        if self.volume_dots.ignore_opening_burst_in_scale == enabled {
            return false;
        }
        self.volume_dots.ignore_opening_burst_in_scale = enabled;
        true
    }

    /// Restore the depth map's defaults, keeping capture, its bucket and the whole
    /// bubble layer, which owns its own panel and reset.
    pub fn reset_l2_visuals(&mut self) {
        *self = Self {
            enabled: self.enabled,
            price_grouping: self.price_grouping,
            show_aggressions: self.show_aggressions,
            bubble_cluster_ms: self.bubble_cluster_ms,
            bubble_dust_merge_ms: self.bubble_dust_merge_ms,
            bubble_candle_summary: self.bubble_candle_summary,
            volume_dots: self.volume_dots,
            bubble_region_rows: self.bubble_region_rows,
            bubble_region_ms: self.bubble_region_ms,
            bubbles: self.bubbles.clone(),
            live_lane: self.live_lane.clone(),
            ..Self::default()
        };
    }

    /// Restore the bubble layer's defaults. The native tape and tape only
    /// are the pane's mode, not its look, and stay.
    pub fn reset_bubble_visuals(&mut self) {
        let defaults = Self::default();
        self.bubble_cluster_ms = defaults.bubble_cluster_ms;
        self.bubble_dust_merge_ms = defaults.bubble_dust_merge_ms;
        self.bubble_candle_summary = defaults.bubble_candle_summary;
        self.volume_dots = defaults.volume_dots;
        self.bubble_region_rows = defaults.bubble_region_rows;
        self.bubble_region_ms = defaults.bubble_region_ms;
        self.bubbles = defaults.bubbles;
        self.live_lane = LiveLaneStyle {
            native_tape: self.live_lane.native_tape,
            tape_only: self.live_lane.tape_only,
            ..defaults.live_lane
        };
    }

    /// Whether any pane still draws the depth map.
    ///
    /// Hiding the map on the candles while the tape still shows it never stops the
    /// projection; a tape that is switched off asks for nothing.
    #[must_use]
    pub fn depth_visible_anywhere(&self) -> bool {
        self.depth_visible() || self.lane_depth_drawn()
    }

    /// Whether any pane still draws the aggression bubbles. Same rule as
    /// [`depth_visible_anywhere`](Self::depth_visible_anywhere).
    #[must_use]
    pub fn aggressions_visible_anywhere(&self) -> bool {
        self.show_aggressions || self.lane_aggressions_drawn()
    }

    /// Whether any order-flow layer asks for a projection.
    ///
    /// The depth map and the aggression bubbles are independent: either one
    /// alone keeps the pipeline alive, and neither can switch the other off.
    /// [`projection_demand`](Self::projection_demand) asks too, and the tape's best bid/ask
    /// lines ([`LiveLaneStyle::bbo_lines`]) are a layer of their own.
    #[must_use]
    pub fn any_layer_enabled(&self) -> bool {
        self.depth_visible_anywhere()
            || self.aggressions_visible_anywhere()
            || self.projection_demand
            || (self.lane_enabled() && self.live_lane.bbo_lines)
    }

    /// Whether displayed-liquidity reductions need to be computed at all.
    ///
    /// The two depletion layers share one computation; either alone keeps it
    /// on; with both off, bubbles also lose their consumption marks.
    #[must_use]
    pub fn liquidity_events_enabled(&self) -> bool {
        self.show_aligned_depletion || self.show_unattributed_reductions
    }

    /// Return a copy whose numeric values are safe for allocation and math.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.sanitize();
        self
    }

    /// Sanitize in place, returning whether any field was changed.
    pub fn sanitize(&mut self) -> bool {
        let before = self.clone();
        self.retention_ms = self.retention_ms.clamp(MIN_RETENTION_MS, MAX_RETENTION_MS);
        if self.price_grouping <= Decimal::ZERO {
            self.price_grouping = Decimal::new(1, 2);
        }
        self.display_grouping = self.display_grouping.sanitized();
        if !self.opacity.is_finite() {
            self.opacity = 0.9;
        }
        self.opacity = self.opacity.clamp(0.0, 1.0);
        if !self.gamma.is_finite() || self.gamma <= 0.0 {
            self.gamma = 1.0;
        }
        self.gamma = self.gamma.clamp(0.1, 5.0);
        if !self.min_unattributed_reduction.is_finite() {
            self.min_unattributed_reduction = 0.5;
        }
        self.min_unattributed_reduction = self.min_unattributed_reduction.clamp(0.0, 1.0);
        if !self.min_unattributed_pull_share.is_finite() {
            self.min_unattributed_pull_share = 0.25;
        }
        self.min_unattributed_pull_share = self.min_unattributed_pull_share.clamp(0.0, 1.0);
        self.bubble_cluster_ms = self.bubble_cluster_ms.clamp(0, MAX_BUBBLE_CLUSTER_MS);
        self.bubble_dust_merge_ms = self.bubble_dust_merge_ms.clamp(0, MAX_BUBBLE_DUST_MERGE_MS);
        self.bubble_region_rows = self.bubble_region_rows.clamp(1, MAX_BUBBLE_REGION_ROWS);
        self.bubble_region_ms = self.bubble_region_ms.clamp(0, MAX_BUBBLE_REGION_MS);
        self.bubbles.sanitize();
        if let Some(tick) = &mut self.volume_dots.tick_bubbles {
            tick.sanitize();
        }
        self.volume_dots.full_quantity =
            sane_volume_dot_full_quantity(self.volume_dots.full_quantity);
        self.live_lane.sanitize();
        self.liquidity_correlation_ms = self
            .liquidity_correlation_ms
            .clamp(0, MAX_LIQUIDITY_CORRELATION_MS);
        self.max_history_runs = self.max_history_runs.clamp(1, 10_000_000);
        self.max_history_bytes = self.max_history_bytes.clamp(1_024, 2 * 1024 * 1024 * 1024);
        self.max_aggressions = self.max_aggressions.clamp(1, 5_000_000);
        self.max_visible_cells = self.max_visible_cells.clamp(1, 4_000_000);
        self.max_aggression_primitives = self.max_aggression_primitives.clamp(1, 1_000_000);
        self.intensity_mode = self.intensity_mode.clone().sanitized();
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Volume dots have a full-size quantity of their own, 20 000 contracts by
    /// default, kept to a range a dot can be drawn against.
    #[test]
    fn volume_dots_have_their_own_bounded_scale() {
        let config = HeatmapConfig::default();
        assert!(!config.volume_dots.enabled);
        assert_eq!(
            config.volume_dots.full_quantity,
            DEFAULT_VOLUME_DOT_FULL_QUANTITY
        );
        assert_eq!(DEFAULT_VOLUME_DOT_FULL_QUANTITY, 20_000.0);
        for (asked, kept) in [
            (0.0, 1.0),
            (-5.0, 1.0),
            (f64::NAN, DEFAULT_VOLUME_DOT_FULL_QUANTITY),
            (f64::INFINITY, DEFAULT_VOLUME_DOT_FULL_QUANTITY),
            (1e12, 10_000_000.0),
            (250.0, 250.0),
        ] {
            let mut config = HeatmapConfig::default();
            config.volume_dots.full_quantity = asked;
            assert_eq!(
                config.sanitized().volume_dots.full_quantity,
                kept,
                "{asked}"
            );
        }
    }

    #[test]
    fn defaults_are_off_and_bounded() {
        let config = HeatmapConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.retention_ms, DEFAULT_RETENTION_MS);
        assert!(config.price_grouping > Decimal::ZERO);
        assert_eq!(
            config.display_grouping,
            DisplayGrouping::Adaptive {
                target_rows: DEFAULT_ADAPTIVE_ROWS
            }
        );
        assert!((0.0..=1.0).contains(&config.opacity));
        assert!(config.gamma > 0.0);
        assert!(!config.show_aggressions);
        // The candles open clean; the tape does not. Its whole job is the book
        // and the prints landing into it, so it opens with both — and that is
        // what holds the aggression pipeline open from the first frame, where
        // a fresh config used to be wholly inert.
        assert!(config.lane_enabled());
        assert!(config.lane_aggressions_drawn());
        assert!(config.any_layer_enabled());
        assert!(
            !HeatmapConfig {
                live_lane: LiveLaneStyle {
                    enabled: false,
                    ..LiveLaneStyle::default()
                },
                ..HeatmapConfig::default()
            }
            .any_layer_enabled(),
            "and with the tape off there is nothing left asking for a projection"
        );
        assert_eq!(config.bubble_cluster_ms, DEFAULT_BUBBLE_CLUSTER_MS);
        assert_eq!(config.bubble_dust_merge_ms, DEFAULT_BUBBLE_DUST_MERGE_MS);
        // Summarizing a closed bar throws away the intra-bar detail on
        // purpose, so nobody gets it without asking.
        assert!(!config.bubble_candle_summary);
        // The lane still inherits every *bubble* decision history makes —
        // clustering, radii, regions — and only its own visibility is its own.
        assert_eq!(config.live_lane, LiveLaneStyle::default());
        assert_eq!(config.live_lane.cluster_ms, None);
        assert_eq!(
            config
                .live_lane
                .effective_cluster_ms(config.bubble_cluster_ms, 8_000),
            DEFAULT_BUBBLE_CLUSTER_MS
        );
        assert_eq!(
            config.live_lane.scaled_radii(&config.bubbles),
            (config.bubbles.min_radius, config.bubbles.max_radius)
        );
        assert!(
            !config.bubbles.hollow_small_buys,
            "a small print keeps its fill; side is carried by luminance and the nudge"
        );
        assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
        assert_eq!(config.bubbles.max_radius, DEFAULT_BUBBLE_MAX_RADIUS);
        // Every visual layer defaults to on: gaining per-layer switches must
        // change no pixels until someone actually flips one. The depth map
        // still draws nothing here, because nothing is being recorded yet —
        // recording and drawing are separate questions.
        assert!(config.show_depth);
        assert!(!config.depth_visible());
        assert!(config.show_liquidity);
        assert!(config.show_buy_aggressions);
        assert!(config.show_sell_aggressions);
        assert!(config.show_aligned_depletion);
        assert!(config.show_unattributed_reductions);
        assert!(config.show_gaps);
        assert!(config.liquidity_events_enabled());
        assert_eq!(
            config.liquidity_correlation_ms,
            DEFAULT_LIQUIDITY_CORRELATION_MS
        );
        assert!(config.show_legend);
        assert!(config.show_status_badge);
        assert_eq!(config.palette, theme::PaletteChoice::Inherited);
        assert_eq!(config.max_visible_cells, 12_000);
        assert_eq!(config.max_aggression_primitives, 700);
    }

    #[test]
    fn sanitizes_invalid_values_without_enabling_the_feature() {
        let mut config = HeatmapConfig {
            enabled: false,
            retention_ms: i64::MAX,
            price_grouping: Decimal::ZERO,
            display_grouping: DisplayGrouping::Multiple(0),
            opacity: f32::NAN,
            gamma: -1.0,
            bubble_cluster_ms: i64::MAX,
            bubble_dust_merge_ms: i64::MAX,
            bubbles: BubbleStyle {
                opacity: f32::NAN,
                max_radius: 900.0,
                ..BubbleStyle::default()
            },
            live_lane: LiveLaneStyle {
                width_share: f32::NAN,
                window: LaneWindow::Auto { zoom: 900.0 },
                cluster_ms: Some(i64::MIN),
                radius_scale: 900.0,
                show_marks: true,
                enabled: true,
                show_depth: true,
                show_aggressions: true,
                native_tape: false,
                depth_time_averaging: false,
                forward_book_preview: false,
                bbo_lines: true,
                stable_size: false,
                tape_only: false,
                fold_market_closed: true,
                market_hold: MarketHold::default(),
                old_tape_fold: OldTapeFold::default(),
                drag_close: None,
            },
            liquidity_correlation_ms: i64::MIN,
            max_history_runs: 0,
            max_history_bytes: 0,
            max_aggressions: 0,
            max_visible_cells: 0,
            max_aggression_primitives: 0,
            intensity_mode: IntensityMode::Fixed(Decimal::ZERO),
            ..HeatmapConfig::default()
        };

        assert!(config.sanitize());
        assert!(!config.enabled);
        assert_eq!(config.retention_ms, MAX_RETENTION_MS);
        assert_eq!(config.price_grouping, Decimal::new(1, 2));
        assert_eq!(config.display_grouping, DisplayGrouping::Multiple(1));
        assert_eq!(config.opacity, 0.9);
        assert_eq!(config.gamma, 1.0);
        assert_eq!(config.bubble_cluster_ms, MAX_BUBBLE_CLUSTER_MS);
        assert_eq!(config.bubble_dust_merge_ms, MAX_BUBBLE_DUST_MERGE_MS);
        assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
        assert_eq!(config.bubbles.max_radius, MAX_BUBBLE_MAX_RADIUS);
        assert_eq!(config.live_lane.width_share, DEFAULT_LIVE_LANE_SHARE);
        assert_eq!(
            config.live_lane.window,
            LaneWindow::Auto {
                zoom: MAX_LIVE_LANE_ZOOM
            }
        );
        assert_eq!(config.live_lane.cluster_ms, Some(0));
        assert_eq!(config.live_lane.radius_scale, MAX_LIVE_LANE_RADIUS_SCALE);
        assert_eq!(config.liquidity_correlation_ms, 0);
        assert_eq!(config.max_history_runs, 1);
        assert_eq!(config.max_history_bytes, 1_024);
        assert_eq!(config.max_aggressions, 1);
        assert_eq!(config.max_visible_cells, 1);
        assert_eq!(config.max_aggression_primitives, 1);
        assert_eq!(config.intensity_mode, IntensityMode::VisibleP99);
    }

    /// The two panes are switched apart, and neither switch may starve the
    /// other pane of the projection that feeds it.
    #[test]
    fn hiding_a_layer_on_one_pane_leaves_the_other_drawing_and_fed() {
        let mut config = HeatmapConfig {
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            ..HeatmapConfig::default()
        };
        // Two switches, two panes, and the tape's are on out of the box.
        assert!(config.depth_visible() && config.lane_depth_drawn());
        assert!(config.show_aggressions && config.lane_aggressions_drawn());

        // The candles go quiet; the tape was never asked anything and keeps
        // both layers.
        config.show_depth = false;
        config.show_aggressions = false;
        assert!(!config.depth_visible(), "the candles are clear");
        assert!(config.lane_depth_drawn(), "the tape still has the book");
        assert!(config.lane_aggressions_drawn(), "and the prints");
        assert!(
            config.any_layer_enabled(),
            "a tape nobody switched off may not lose the projection that feeds it"
        );

        // The other way round: the tape is cleared, the candles keep drawing.
        config.show_depth = true;
        config.live_lane.show_depth = false;
        config.live_lane.show_aggressions = false;
        assert!(config.depth_visible() && !config.lane_depth_drawn());
        assert!(config.any_layer_enabled());

        // Only with every pane's every layer off does the pipeline stand down
        // — and a surface that is not a layer can still hold it open. The
        // tape's best bid/ask lines are a layer too: on, they keep it up.
        config.show_depth = false;
        assert!(config.any_layer_enabled(), "the tape's lines still draw");
        config.live_lane.bbo_lines = false;
        assert!(!config.any_layer_enabled());
        config.projection_demand = true;
        assert!(config.any_layer_enabled());

        // Capture still gates the map on both panes: a map with nothing
        // recorded behind it is not a map anywhere.
        config.projection_demand = false;
        config.enabled = false;
        config.show_depth = true;
        config.live_lane.show_depth = true;
        assert!(!config.depth_visible() && !config.lane_depth_drawn());
    }

    /// The tape's own switch is a gate over what it draws, never an eraser of
    /// what it was set to draw.
    #[test]
    fn taking_the_tape_off_the_canvas_reserves_nothing_and_forgets_nothing() {
        let mut config = HeatmapConfig {
            enabled: true,
            show_depth: false,
            show_aggressions: false,
            ..HeatmapConfig::default()
        };
        assert!(config.lane_enabled(), "a fresh tape is on the canvas");
        assert!(
            config.lane_depth_drawn() && config.lane_aggressions_drawn(),
            "with the book and the prints, whatever the candles are showing"
        );
        assert!(
            config.any_layer_enabled(),
            "so the projection runs for the tape alone"
        );
        assert!(config.live_lane.resolved_width_px(1_000.0) > 0.0);

        config.live_lane.enabled = false;
        assert!(
            !config.lane_depth_drawn() && !config.lane_aggressions_drawn(),
            "nothing reaches a canvas with no tape on it"
        );
        assert!(
            !config.any_layer_enabled(),
            "and nothing is projected on its account"
        );
        assert_eq!(
            config.live_lane.resolved_width_px(1_000.0),
            0.0,
            "the band is not reserved: the candles take the whole canvas"
        );
        assert!(
            config.lane_depth_visible() && config.lane_aggressions_visible(),
            "the switches themselves are untouched"
        );

        config.live_lane.enabled = true;
        assert!(
            config.lane_depth_drawn() && config.lane_aggressions_drawn(),
            "so switching the tape back on returns the tape that was switched off"
        );
    }

    /// Processing and presentation are two questions. The native tape decides
    /// how the tape is built; tape only decides whether the candles give the
    /// whole pane to it. Beside the candles the book still reaches them, and
    /// only the candle-slot marks go, because the native tape keys every print
    /// on its own execution time and price.
    #[test]
    fn the_native_tape_is_processing_and_tape_only_is_presentation() {
        let mut config = HeatmapConfig::default();
        assert!(!config.native_tape() && !config.tape_only());

        // The native tape is drawn in execution-coordinate volume dots.
        config.volume_dots.enabled = true;
        config.live_lane.native_tape = true;
        assert!(config.native_tape(), "beside the candles");
        assert!(!config.tape_only(), "the candles stay on the pane");
        let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
        assert!(
            !style.aggression_layer,
            "the native tape makes no candle-slot marks"
        );
        assert_eq!(
            style.depth_layer,
            config.depth_visible(),
            "the book still reaches the candles beside the tape"
        );
        assert!(style.lane_aggression_layer);

        config.live_lane.native_tape = false;
        config.live_lane.tape_only = true;
        assert!(config.native_tape(), "tape only is always the native tape");
        assert!(config.tape_only());
        let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
        assert!(!style.aggression_layer && !style.depth_layer);

        config.live_lane.native_tape = true;
        config.live_lane.enabled = false;
        assert!(
            !config.native_tape() && !config.tape_only(),
            "with the tape off the original chart returns"
        );
    }

    /// The native tape is a tape of execution-coordinate volume dots. Asked
    /// for without them there is no such tape to build, so nothing about the
    /// pane changes: the ordinary lane, its clock, and the candle bubbles it
    /// always had. Tape only keeps drawing what it drew, dots or not.
    #[test]
    fn the_native_switch_without_volume_dots_leaves_the_ordinary_lane() {
        let mut config = HeatmapConfig::default();
        config.live_lane.native_tape = true;
        assert!(!config.volume_dots.enabled);
        assert!(!config.native_tape(), "no execution tape to build");
        let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
        assert_eq!(
            style.aggression_layer, config.show_aggressions,
            "the candles keep their bubbles"
        );

        config.live_lane.native_tape = false;
        config.live_lane.tape_only = true;
        assert!(
            config.native_tape(),
            "tape only is the native tape, dots or not"
        );
        let style = theme::OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
        assert!(!style.aggression_layer);
    }

    #[test]
    fn each_visual_layer_switches_on_its_own() {
        let bubbles_only = HeatmapConfig {
            show_aggressions: true,
            ..HeatmapConfig::default()
        };
        assert!(!bubbles_only.enabled);
        assert!(bubbles_only.any_layer_enabled());

        let depth_only = HeatmapConfig {
            enabled: true,
            ..HeatmapConfig::default()
        };
        assert!(!depth_only.show_aggressions);
        assert!(depth_only.any_layer_enabled());
    }

    #[test]
    fn clamps_opacity_gamma_and_retention() {
        let high = HeatmapConfig {
            retention_ms: i64::MIN,
            opacity: 7.0,
            gamma: 99.0,
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(high.retention_ms, MIN_RETENTION_MS);
        assert_eq!(high.opacity, 1.0);
        assert_eq!(high.gamma, 5.0);

        let low = HeatmapConfig {
            gamma: 0.001,
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(low.gamma, 0.1);
    }

    #[test]
    fn a_positive_fixed_scale_survives_sanitization() {
        let config = HeatmapConfig {
            intensity_mode: IntensityMode::Fixed(Decimal::from(25)),
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(
            config.intensity_mode,
            IntensityMode::Fixed(Decimal::from(25))
        );
    }

    #[test]
    fn sanitizing_the_heatmap_config_also_sanitizes_its_bubbles() {
        let config = HeatmapConfig {
            bubbles: BubbleStyle {
                opacity: f32::NAN,
                ..BubbleStyle::default()
            },
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(config.bubbles.opacity, DEFAULT_BUBBLE_OPACITY);
    }

    #[test]
    fn sanitizes_adaptive_rows_and_temporal_windows() {
        let zero_rows = HeatmapConfig {
            display_grouping: DisplayGrouping::Adaptive { target_rows: 0 },
            bubble_cluster_ms: -5,
            bubble_dust_merge_ms: -1,
            liquidity_correlation_ms: i64::MAX,
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(zero_rows.display_grouping, DisplayGrouping::default());
        assert_eq!(zero_rows.bubble_cluster_ms, 0);
        assert_eq!(zero_rows.bubble_dust_merge_ms, 0);
        assert_eq!(
            zero_rows.liquidity_correlation_ms,
            MAX_LIQUIDITY_CORRELATION_MS
        );

        let bounded_rows = HeatmapConfig {
            display_grouping: DisplayGrouping::Adaptive {
                target_rows: u32::MAX,
            },
            ..HeatmapConfig::default()
        }
        .sanitized();
        assert_eq!(
            bounded_rows.display_grouping,
            DisplayGrouping::Adaptive {
                target_rows: MAX_ADAPTIVE_ROWS
            }
        );
    }

    #[test]
    fn the_opening_scale_preference_reports_only_a_real_change() {
        let mut config = HeatmapConfig::default();
        assert!(!config.set_ignore_opening_burst_in_scale(false));
        assert!(config.set_ignore_opening_burst_in_scale(true));
        assert!(config.volume_dots.ignore_opening_burst_in_scale);
        assert!(!config.set_ignore_opening_burst_in_scale(true));
    }

    #[test]
    fn only_a_native_tape_of_volume_dots_draws_prints_immediately() {
        let mut config = HeatmapConfig::default();
        config.live_lane.enabled = true;
        config.live_lane.tape_only = true;
        assert!(!config.immediate_tape(), "tape only without volume dots");
        config.volume_dots.enabled = true;
        assert!(config.immediate_tape());
        config.live_lane.enabled = false;
        assert!(!config.immediate_tape(), "no tape on the canvas");
    }

    #[test]
    fn each_visual_reset_keeps_the_other_layer_and_the_panes_mode() {
        let mut edited = HeatmapConfig::default();
        edited.enabled = true;
        edited.show_legend = !edited.show_legend;
        edited.opacity = 0.3;
        edited.bubble_cluster_ms += 100;
        edited.volume_dots.enabled = true;
        edited.live_lane.tape_only = true;
        edited.live_lane.show_marks = !edited.live_lane.show_marks;

        let mut l2 = edited.clone();
        l2.reset_l2_visuals();
        assert_eq!(l2.show_legend, HeatmapConfig::default().show_legend);
        assert_eq!(l2.opacity, HeatmapConfig::default().opacity);
        assert!(l2.enabled, "capture stays");
        assert_eq!(l2.bubble_cluster_ms, edited.bubble_cluster_ms);
        assert_eq!(l2.volume_dots, edited.volume_dots);
        assert_eq!(l2.live_lane, edited.live_lane);

        let mut bubbles = edited.clone();
        bubbles.reset_bubble_visuals();
        let defaults = HeatmapConfig::default();
        assert_eq!(bubbles.bubble_cluster_ms, defaults.bubble_cluster_ms);
        assert_eq!(bubbles.volume_dots, defaults.volume_dots);
        assert_eq!(bubbles.live_lane.show_marks, defaults.live_lane.show_marks);
        assert!(bubbles.live_lane.tape_only, "the pane's mode stays");
        assert_eq!(bubbles.opacity, edited.opacity, "the depth map stays");
        assert_eq!(bubbles.show_legend, edited.show_legend);
    }
}

pub mod controls;
pub mod painting;
pub mod preview;
