//! Sanitized runtime configuration for the order-book heatmap.

use rust_decimal::Decimal;

use crate::capture::{CaptureConfig, CaptureSettings};
pub use crate::capture::{
    DEFAULT_ADAPTIVE_ROWS, DEFAULT_BUBBLE_CLUSTER_MS, DEFAULT_LIQUIDITY_CORRELATION_MS,
    DEFAULT_RETENTION_MS, DisplayGrouping, IntensityMode, MAX_ADAPTIVE_ROWS, MAX_BUBBLE_CLUSTER_MS,
    MAX_DISPLAY_GROUP_MULTIPLE, MAX_LIQUIDITY_CORRELATION_MS, MAX_RETENTION_MS, MIN_ADAPTIVE_ROWS,
    MIN_RETENTION_MS,
};
use crate::heat_profile::HeatProfile;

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
pub(crate) mod exact;
mod heat_look;
pub use crate::heat_profile::HeatColours;
pub use heat_look::HeatModel;
mod lane;
mod lane_fold;
mod lane_view;
mod palette;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod theme;
mod tick_bubbles;
mod viewport_bubbles;
pub use tick_bubbles::{TickBubbleStyle, TickLook, TickReferenceMode, TickTuning};
pub use viewport_bubbles::ViewportBubbleScale;

pub use crate::lane_window::{
    DEFAULT_LIVE_LANE_ZOOM, LANE_WINDOW_PRESETS_MS, LaneWindow, MAX_LIVE_LANE_WINDOW_MS,
    MAX_LIVE_LANE_ZOOM, MIN_LIVE_LANE_WINDOW_MS, MIN_LIVE_LANE_ZOOM, format_window_ms,
    lane_lag_label, lane_time_ticks, lane_window_label, lane_window_options, lane_window_pick,
    same_lane_window,
};
pub use bubbles::{
    BubbleRenderMode, BubbleSizeReference, BubbleStyle, DEFAULT_BUBBLE_MAX_RADIUS,
    DEFAULT_BUBBLE_MIN_RADIUS, DEFAULT_BUBBLE_OPACITY, DEFAULT_DETAIL_MIN_RADIUS,
    DEFAULT_LABEL_MIN_RADIUS, DEFAULT_LABEL_MIN_RADIUS_SHARE, DEFAULT_READABLE_MIN_RADIUS,
    DEFAULT_SPHERE_HIGHLIGHT, DEFAULT_SPHERE_SHADING, DisplayFloor, GOLDEN_ANGLE, INV_PHI,
    INV_PHI_2, INV_PHI_3, MAX_BUBBLE_MAX_RADIUS, MAX_BUBBLE_MIN_RADIUS, MAX_READABLE_MIN_RADIUS,
    MIN_BUBBLE_MAX_RADIUS, PHI, bubble_halo_padding, bubble_radius, side_offset_y,
};
pub use lane::{
    CANDLE_DOT_RADIUS_SHARE, DEFAULT_LIVE_LANE_RADIUS_SCALE, DEFAULT_LIVE_LANE_SHARE,
    DOT_TAPE_WINDOW_MS, LiveLaneStyle, MAX_LIVE_LANE_RADIUS_SCALE, MAX_LIVE_LANE_SHARE,
    MIN_LIVE_LANE_RADIUS_SCALE, MIN_LIVE_LANE_SHARE, MIN_LIVE_LANE_WIDTH_PX,
};
pub use lane_fold::{
    FoldRail, LANE_FOLD_AT_PX, LANE_FOLD_HIT_PX, LaneDividerDrag, LaneFold, MarketHold, OldTapeFold,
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

exact::exact_fields! {
    VolumeDotStyle {
        tick_bubbles, enabled, full_quantity, auto_full, ignore_opening_burst_in_scale,
    }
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

/// Default window over which prints too small to read are folded together.
pub const DEFAULT_BUBBLE_DUST_MERGE_MS: i64 = 1_500;
pub const MAX_BUBBLE_DUST_MERGE_MS: i64 = 30_000;
/// Widest regional fold accepted, in visual price rows per region.
pub const MAX_BUBBLE_REGION_ROWS: u32 = 64;
/// Default temporal window of one regional fold.
pub const DEFAULT_BUBBLE_REGION_MS: i64 = 1_000;
pub const MAX_BUBBLE_REGION_MS: i64 = 10_000;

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
    /// The bucket the trader applied by hand, which the engine's auto-size
    /// never replaces; `None` sizes it from the instrument.
    pub chosen_price_grouping: Option<Decimal>,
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
    /// Display-only; each `show_*` flag matches one row of the pane's help.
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
    pub palette: theme::PaletteChoice,
    /// Maximum number of closed RLE runs retained. Active levels are separate.
    pub max_history_runs: usize,
    /// Approximate byte budget for the whole retained history; see
    /// [`CaptureConfig::max_history_bytes`](crate::capture::CaptureConfig::max_history_bytes).
    pub max_history_bytes: usize,
    /// Maximum number of aggressive executions retained.
    pub max_aggressions: usize,
    /// Maximum number of renderable heatmap cells returned by one projection.
    /// Also caps the liquidity-event primitives (a shared safety budget).
    pub max_visible_cells: usize,
    /// Maximum number of aggression primitives returned by one projection.
    pub max_aggression_primitives: usize,
    pub intensity_mode: IntensityMode,
    /// How this asset's book reads as heat: its band cuts and ramp. Never
    /// persisted: the pane reads it from [`Self::heat_colours`], else from the
    /// app config's `symbol_heat_profiles`.
    pub heat_profile: HeatProfile,
    /// The colours the trader chose for this asset; `None` follows the app
    /// config, which reads bluish unless it picks another.
    pub heat_colours: Option<HeatColours>,
    /// Whether a script on the tab reads the book's facts, so prints are
    /// recorded with every layer off ([`Self::records_prints`]). Not a user
    /// setting and never persisted: the tab states it every frame. Never read
    /// by a projection or a painter.
    pub script_demand: bool,
}

exact::exact_fields! {
    HeatmapConfig {
        enabled, retention_ms, price_grouping, chosen_price_grouping, display_grouping, opacity, gamma,
        show_aggressions, projection_demand, bubble_cluster_ms, bubble_dust_merge_ms,
        bubble_region_rows, bubble_region_ms, bubble_candle_summary, volume_dots, bubbles,
        live_lane, show_depth, show_liquidity, show_buy_aggressions, show_sell_aggressions,
        show_aligned_depletion, show_unattributed_reductions, show_gaps,
        min_unattributed_reduction, min_unattributed_pull_share, liquidity_correlation_ms,
        palette, max_history_runs, max_history_bytes,
        max_aggressions, max_visible_cells, max_aggression_primitives, intensity_mode,
        // Last: a first difference here is the only one.
        heat_profile, heat_colours, script_demand,
    }
}

impl Default for HeatmapConfig {
    fn default() -> Self {
        let capture = CaptureConfig::default();
        Self {
            enabled: false,
            retention_ms: capture.retention_ms,
            price_grouping: capture.price_grouping,
            chosen_price_grouping: None,
            display_grouping: DisplayGrouping::default(),
            opacity: 0.9,
            gamma: capture.gamma,
            show_aggressions: false,
            projection_demand: false,
            bubble_cluster_ms: capture.bubble_cluster_ms,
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
            liquidity_correlation_ms: capture.liquidity_correlation_ms,
            palette: theme::PaletteChoice::Inherited,
            max_history_runs: capture.max_history_runs,
            max_history_bytes: capture.max_history_bytes,
            max_aggressions: capture.max_aggressions,
            max_visible_cells: 12_000,
            max_aggression_primitives: 700,
            intensity_mode: capture.intensity_mode,
            heat_profile: capture.heat_profile,
            heat_colours: None,
            script_demand: false,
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

    /// Whether the native tape draws volume dots, and whether those keep one
    /// fixed size: a stable lane, no automatic full size, a fixed reference.
    #[must_use]
    pub fn native_dots(&self) -> (bool, bool) {
        let native = self.immediate_tape();
        let fixed = native
            && self.live_lane.stable_size
            && !self.volume_dots.auto_full
            && self.bubbles.size_reference == BubbleSizeReference::Fixed;
        (native, fixed)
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
    /// bubble layer, its palette included, which owns its own panel and reset.
    pub fn reset_l2_visuals(&mut self) {
        *self = Self {
            enabled: self.enabled,
            price_grouping: self.price_grouping,
            chosen_price_grouping: self.chosen_price_grouping,
            show_aggressions: self.show_aggressions,
            bubble_cluster_ms: self.bubble_cluster_ms,
            bubble_dust_merge_ms: self.bubble_dust_merge_ms,
            bubble_candle_summary: self.bubble_candle_summary,
            volume_dots: self.volume_dots,
            bubble_region_rows: self.bubble_region_rows,
            bubble_region_ms: self.bubble_region_ms,
            bubbles: self.bubbles.clone(),
            live_lane: self.live_lane.clone(),
            palette: self.palette,
            ..Self::default()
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

    /// Whether any pane draws what the settled half holds: finished bars'
    /// heat, gaps, reductions or bubbles. With none, new history alone never
    /// rebuilds it, whatever else keeps the projection on
    /// ([`any_layer_enabled`](Self::any_layer_enabled)).
    #[must_use]
    pub fn settled_half_drawn(&self) -> bool {
        self.depth_visible_anywhere() || self.aggressions_visible_anywhere()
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

    /// Whether prints reach the history: some layer asks for a projection, or
    /// a script reads the book, whose drops a print labels. Only recording
    /// follows the script: it builds no frame and paints nothing.
    #[must_use]
    pub fn records_prints(&self) -> bool {
        self.any_layer_enabled() || self.script_demand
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
        let capture = self.capture().sanitized();
        self.retention_ms = capture.retention_ms;
        self.price_grouping = capture.price_grouping;
        self.gamma = capture.gamma;
        self.bubble_cluster_ms = capture.bubble_cluster_ms;
        self.liquidity_correlation_ms = capture.liquidity_correlation_ms;
        self.max_history_runs = capture.max_history_runs;
        self.max_history_bytes = capture.max_history_bytes;
        self.max_aggressions = capture.max_aggressions;
        self.intensity_mode = capture.intensity_mode;
        self.display_grouping = self.display_grouping.sanitized();
        if !self.opacity.is_finite() {
            self.opacity = 0.9;
        }
        self.opacity = self.opacity.clamp(0.0, 1.0);
        if !self.min_unattributed_reduction.is_finite() {
            self.min_unattributed_reduction = 0.5;
        }
        self.min_unattributed_reduction = self.min_unattributed_reduction.clamp(0.0, 1.0);
        if !self.min_unattributed_pull_share.is_finite() {
            self.min_unattributed_pull_share = 0.25;
        }
        self.min_unattributed_pull_share = self.min_unattributed_pull_share.clamp(0.0, 1.0);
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
        self.max_visible_cells = self.max_visible_cells.clamp(1, 4_000_000);
        self.max_aggression_primitives = self.max_aggression_primitives.clamp(1, 1_000_000);
        *self != before
    }
}

impl CaptureSettings for HeatmapConfig {
    fn sanitized(self) -> Self {
        HeatmapConfig::sanitized(self)
    }

    fn capture(&self) -> CaptureConfig {
        CaptureConfig {
            price_grouping: self.price_grouping,
            retention_ms: self.retention_ms,
            bubble_cluster_ms: self.bubble_cluster_ms,
            liquidity_correlation_ms: self.liquidity_correlation_ms,
            max_history_runs: self.max_history_runs,
            max_history_bytes: self.max_history_bytes,
            max_aggressions: self.max_aggressions,
            intensity_mode: self.intensity_mode.clone(),
            gamma: self.gamma,
            heat_profile: self.heat_profile,
            size_reference: self.bubbles.size_reference,
            fixed_size_reference: self.bubbles.fixed_reference_decimal().unwrap_or_default(),
        }
    }

    fn set_price_grouping(&mut self, grouping: Decimal) {
        self.price_grouping = grouping;
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod config_tests;

pub mod controls;
pub mod painting;
