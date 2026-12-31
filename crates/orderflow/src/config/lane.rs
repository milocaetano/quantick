//! The live-lane family: how much market time the tape shows
//! ([`LaneWindow`]), how the tape is drawn and clustered ([`LiveLaneStyle`]),
//! what it looks like on disk, and the labels the lane's menu and axis print.
//!
//! The parent module owns the shared validation (`finite_clamp`) and the
//! [`HeatmapConfig`](super::HeatmapConfig) that carries one of these; the
//! bubble radii the lane scales come from the sibling bubble family.

use serde::{Deserialize, Serialize};

use super::bubbles::{
    BubbleStyle, MAX_BUBBLE_MAX_RADIUS, MAX_BUBBLE_MIN_RADIUS, MIN_BUBBLE_MAX_RADIUS,
};
use super::lane_fold::{LaneFold, MarketHold, OldTapeFold, beside_width_px};
use super::lane_view::LaneView;
use super::{MAX_BUBBLE_CLUSTER_MS, finite_clamp};
use crate::lane_window::{DEFAULT_LIVE_LANE_ZOOM, LaneWindow};

/// The largest radius of a volume dot on the candles, as a share of the
/// style's: the candle is what reads there, the dots only mark the flow.
pub const CANDLE_DOT_RADIUS_SHARE: f32 = 0.4;

/// Default share of the chart width taken by the live lane.
pub const DEFAULT_LIVE_LANE_SHARE: f32 = 0.35;
/// Narrowest live lane accepted, as a share of the chart.
pub const MIN_LIVE_LANE_SHARE: f32 = 0.05;
/// Widest live lane accepted; a lane that wants the rest is tape only
/// ([`super::lane_view::LaneView`]).
pub const MAX_LIVE_LANE_SHARE: f32 = 1.0 - MIN_LIVE_LANE_SHARE;
/// Narrowest lane the layout will draw, in pixels. Capped by the chart itself,
/// so a tiny window is still split by share.
pub const MIN_LIVE_LANE_WIDTH_PX: f32 = 24.0;
/// Default multiplier applied to the bubble radii inside the live lane.
pub const DEFAULT_LIVE_LANE_RADIUS_SCALE: f32 = 1.0;
/// Bounds accepted for the live lane's radius multiplier.
pub const MIN_LIVE_LANE_RADIUS_SCALE: f32 = 0.25;
pub const MAX_LIVE_LANE_RADIUS_SCALE: f32 = 4.0;

/// The automatic tape window at zoom 1 while bubbles are volume dots, in
/// exchange milliseconds: it follows the zoom, never the bars, so the tape
/// never rescales when a bar closes.
pub const DOT_TAPE_WINDOW_MS: i64 = 15_000;

/// How the rolling tape past the last bar is drawn.
///
/// The live lane is a pane of its own, pinned to the right edge of the chart:
/// a fixed band of screen showing a window of market time that always ends at
/// now, with settings the candles beside it get no say in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "LiveLaneStyleRepr", into = "LiveLaneStyleRepr")]
pub struct LiveLaneStyle {
    /// Width of the lane as a share of the chart, not of the candle, so zooming
    /// the time axis never changes its room and a print slides at a constant
    /// pixels-per-ms rate.
    pub width_share: f32,
    /// How much market time fits in the band. The clustering window follows
    /// what this resolves to ([`effective_cluster_ms`](Self::effective_cluster_ms)).
    pub window: LaneWindow,
    /// Clustering window applied to prints inside the lane, before the window
    /// scales it. `None` inherits [`HeatmapConfig::bubble_cluster_ms`](super::HeatmapConfig::bubble_cluster_ms).
    pub cluster_ms: Option<i64>,
    /// Multiplier applied to both bubble radii inside the lane.
    pub radius_scale: f32,
    /// Whether the lane's boundary and the live-edge line are drawn.
    pub show_marks: bool,
    /// Whether the tape is on the canvas at all. Off, the lane reserves no
    /// width ([`Self::resolved_width_px`] answers zero); the layer switches
    /// keep their values so turning it back on returns the same tape.
    pub enabled: bool,
    /// Whether the depth map is drawn on the tape: the tape's own value, not
    /// the candles'. On by default.
    pub show_depth: bool,
    /// Whether aggression bubbles are drawn on the tape. Same rule as
    /// [`show_depth`](Self::show_depth).
    pub show_aggressions: bool,
    /// The tape is built from each execution's own time and price on the
    /// market clock, and the price axis follows its prints. Processing, not
    /// width. Built only with volume dots on:
    /// [`HeatmapConfig::native_tape`](crate::HeatmapConfig::native_tape)
    /// is the question every processing site asks.
    pub native_tape: bool,
    /// Reduce dense historical depth into labelled duration-weighted cells.
    /// Current constant intervals remain exact.
    pub depth_time_averaging: bool,
    /// The strip between the last candle and the tape previews the current
    /// book, the last known one while the book stays synchronized. A
    /// look that never set it follows [`depth_time_averaging`](Self::depth_time_averaging).
    pub forward_book_preview: bool,
    /// The tape draws the best ask and bid as thin stepped lines from the
    /// history's recorded top of the book ([`BboTrail`](crate::history::BboTrail)).
    pub bbo_lines: bool,
    /// Keep the configured native radius instead of resizing settled marks
    /// for new collisions. Use with a pinned volume reference.
    pub stable_size: bool,
    /// The pane shows the tape alone across the whole canvas, no candles.
    /// Presentation only, and always on the native tape.
    pub tape_only: bool,
    /// Show the candles alone while the market is closed. The asset's, never a
    /// preset's.
    pub fold_market_closed: bool,
    /// Whether the market holds the tape away now, and what that remembers.
    /// Runtime only: nothing writes it to a file.
    pub market_hold: MarketHold,
    /// A file's old closed tape, waiting for the look to carry it out.
    pub old_tape_fold: OldTapeFold,
    /// The side now away was dragged shut, not switched off: it keeps a handle.
    pub shut_by_drag: bool,
    /// This pane's sides were set here, by hand or restored off, so its
    /// `shut_by_drag` outlasts an asset's while the Tape is off. Runtime only.
    pub pane_set: bool,
    /// The side a drag past its threshold would close, shown over the stored view
    /// until the release writes it. Runtime only, like the hold.
    pub drag_close: Option<LaneView>,
}

super::exact::exact_fields! {
    LiveLaneStyle {
        width_share, window, cluster_ms, radius_scale, show_marks, enabled, show_depth,
        show_aggressions, native_tape, depth_time_averaging, forward_book_preview,
        bbo_lines, stable_size, tape_only, fold_market_closed, market_hold, old_tape_fold, drag_close,
        shut_by_drag, pane_set,
    }
}

impl Default for LiveLaneStyle {
    fn default() -> Self {
        Self {
            width_share: DEFAULT_LIVE_LANE_SHARE,
            window: LaneWindow::default(),
            cluster_ms: None,
            radius_scale: DEFAULT_LIVE_LANE_RADIUS_SCALE,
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
            shut_by_drag: false,
            pane_set: false,
            drag_close: None,
        }
    }
}

/// What a [`LiveLaneStyle`] looks like on disk; nothing outside serialization
/// sees it.
///
/// The window is two fields on disk: `time_zoom` where existing presets keep
/// it, and `window_ms`, whose absence means "follow the bars". The layer
/// switches are `Option<bool>` so an absent key reads as on and a written
/// `false` is obeyed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct LiveLaneStyleRepr {
    width_share: f32,
    time_zoom: f32,
    window_ms: Option<i64>,
    cluster_ms: Option<i64>,
    radius_scale: f32,
    show_marks: bool,
    enabled: bool,
    show_depth: Option<bool>,
    show_aggressions: Option<bool>,
    /// Written only when on, so a pane that never asked keeps its file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    native_tape: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    depth_time_averaging: bool,
    /// Absent follows `depth_time_averaging`, and is written only when it
    /// differs from that, so a look saved before the switch keeps its file.
    #[serde(skip_serializing_if = "Option::is_none")]
    forward_book_preview: Option<bool>,
    /// Written only when off, so a file from before the lines reads on.
    #[serde(skip_serializing_if = "std::clone::Clone::clone")]
    bbo_lines: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stable_size: bool,
    /// Written only when on, like `native_tape`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tape_only: bool,
    /// Written only when on, like `native_tape`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shut_by_drag: bool,
    /// Read from a file written while a closed side was stored apart from its
    /// view, and never written ([`LiveLaneStyle::read_old_fold`]).
    #[serde(skip_serializing)]
    fold: LaneFold,
    /// Written only when off, so a file from before the setting reads on.
    #[serde(skip_serializing_if = "std::clone::Clone::clone")]
    fold_market_closed: bool,
}

impl Default for LiveLaneStyleRepr {
    fn default() -> Self {
        Self::from(LiveLaneStyle::default())
    }
}

impl From<LiveLaneStyleRepr> for LiveLaneStyle {
    fn from(repr: LiveLaneStyleRepr) -> Self {
        let mut style = Self {
            width_share: repr.width_share,
            window: repr.window_ms.map_or(
                LaneWindow::Auto {
                    zoom: repr.time_zoom,
                },
                |ms| LaneWindow::Fixed { ms },
            ),
            cluster_ms: repr.cluster_ms,
            radius_scale: repr.radius_scale,
            show_marks: repr.show_marks,
            enabled: repr.enabled,
            show_depth: repr.show_depth.unwrap_or(true),
            show_aggressions: repr.show_aggressions.unwrap_or(true),
            native_tape: repr.native_tape,
            depth_time_averaging: repr.depth_time_averaging,
            forward_book_preview: repr
                .forward_book_preview
                .unwrap_or(repr.depth_time_averaging),
            bbo_lines: repr.bbo_lines,
            stable_size: repr.stable_size,
            tape_only: repr.tape_only,
            fold_market_closed: repr.fold_market_closed,
            market_hold: MarketHold::default(),
            old_tape_fold: OldTapeFold::default(),
            shut_by_drag: repr.shut_by_drag,
            pane_set: false,
            drag_close: None,
        };
        style.read_old_fold(repr.fold);
        style
    }
}

impl From<LiveLaneStyle> for LiveLaneStyleRepr {
    fn from(style: LiveLaneStyle) -> Self {
        // Pinning a window parks the zoom at its default rather than keeping
        // a remembered multiplier.
        let (time_zoom, window_ms) = match style.window {
            LaneWindow::Auto { zoom } => (zoom, None),
            LaneWindow::Fixed { ms } => (DEFAULT_LIVE_LANE_ZOOM, Some(ms)),
        };
        Self {
            width_share: style.width_share,
            time_zoom,
            window_ms,
            cluster_ms: style.cluster_ms,
            radius_scale: style.radius_scale,
            show_marks: style.show_marks,
            enabled: style.enabled,
            show_depth: Some(style.show_depth),
            show_aggressions: Some(style.show_aggressions),
            native_tape: style.native_tape,
            depth_time_averaging: style.depth_time_averaging,
            forward_book_preview: (style.forward_book_preview != style.depth_time_averaging)
                .then_some(style.forward_book_preview),
            bbo_lines: style.bbo_lines,
            stable_size: style.stable_size,
            tape_only: style.tape_only,
            shut_by_drag: style.shut_by_drag,
            fold: LaneFold::Open,
            fold_market_closed: style.fold_market_closed,
        }
    }
}

impl LiveLaneStyle {
    pub fn sanitize(&mut self) {
        self.width_share = finite_clamp(
            self.width_share,
            MIN_LIVE_LANE_SHARE,
            MAX_LIVE_LANE_SHARE,
            DEFAULT_LIVE_LANE_SHARE,
        );
        self.window.sanitize();
        self.radius_scale = finite_clamp(
            self.radius_scale,
            MIN_LIVE_LANE_RADIUS_SCALE,
            MAX_LIVE_LANE_RADIUS_SCALE,
            DEFAULT_LIVE_LANE_RADIUS_SCALE,
        );
        self.cluster_ms = self
            .cluster_ms
            .map(|window| window.clamp(0, MAX_BUBBLE_CLUSTER_MS));
    }

    /// Whether the tape is asked to be native: the switch, or tape only. A
    /// request only, blind to the tape's switch and to volume dots, so it is
    /// what the settings box shows; frames ask
    /// [`HeatmapConfig::native_tape`](crate::HeatmapConfig::native_tape).
    #[must_use]
    pub fn native(&self) -> bool {
        self.native_tape || self.tape_only
    }

    /// Lane width in pixels for a chart this wide, whatever the candles are doing.
    #[must_use]
    pub fn resolved_width_px(&self, chart_width: f32) -> f32 {
        // Downstream reads a zero width as "there is no lane".
        if !self.enabled {
            return 0.0;
        }
        if !chart_width.is_finite() || chart_width <= 0.0 {
            return 0.0;
        }
        match self.shown_view() {
            LaneView::TapeOnly => chart_width,
            LaneView::CandlesOnly => 0.0,
            LaneView::Beside => beside_width_px(chart_width, self.open_share()),
        }
    }

    /// The band the tape takes once it reopens beside the candles on a chart
    /// this wide: every way back opens at the default share ([`Self::open_beside`]).
    #[must_use]
    pub fn reopened_beside_px(chart_width: f32) -> f32 {
        beside_width_px(chart_width, DEFAULT_LIVE_LANE_SHARE)
    }

    /// Market time the lane shows, given the automatic reference window (the
    /// recent bars' typical duration).
    #[must_use]
    pub fn window_ms(&self, reference_ms: i64) -> i64 {
        self.window.resolve_ms(reference_ms)
    }

    /// Clustering window for prints inside the lane, given history's own and
    /// the automatic reference the lane's window is measured against. Scaled
    /// by the resolved window, so a cluster covers a constant distance on screen.
    #[must_use]
    pub fn effective_cluster_ms(&self, history_cluster_ms: i64, reference_ms: i64) -> i64 {
        let base = self.cluster_ms.unwrap_or(history_cluster_ms).max(0);
        if base == 0 {
            // Raw (one bubble per print) survives every window.
            return 0;
        }
        let scaled = (base as f64 / self.window.cluster_scale(reference_ms)).round() as i64;
        scaled.clamp(1, MAX_BUBBLE_CLUSTER_MS)
    }

    /// Bubble radius range inside the lane, given the shared bubble style.
    #[must_use]
    pub fn scaled_radii(&self, bubbles: &BubbleStyle) -> (f32, f32) {
        let scale = if self.radius_scale.is_finite() {
            self.radius_scale
                .clamp(MIN_LIVE_LANE_RADIUS_SCALE, MAX_LIVE_LANE_RADIUS_SCALE)
        } else {
            DEFAULT_LIVE_LANE_RADIUS_SCALE
        };
        let min = (bubbles.min_radius * scale).clamp(0.0, MAX_BUBBLE_MIN_RADIUS);
        let max = (bubbles.max_radius * scale).clamp(MIN_BUBBLE_MAX_RADIUS, MAX_BUBBLE_MAX_RADIUS);
        (min.min(max), max)
    }

    /// The radius range a pane draws its bubbles on: the tape's own scaled
    /// range for a `live` mark, the style's for a candle mark. Volume dots
    /// keep the style's range on the tape and shrink on the candles to
    /// [`CANDLE_DOT_RADIUS_SHARE`] of it, never under the smallest radius.
    #[must_use]
    pub fn pane_radii(&self, bubbles: &BubbleStyle, live: bool, volume_dots: bool) -> (f32, f32) {
        match (live, volume_dots) {
            (true, false) => self.scaled_radii(bubbles),
            (false, true) => {
                let max = (bubbles.max_radius * CANDLE_DOT_RADIUS_SHARE).max(bubbles.min_radius);
                (bubbles.min_radius, max)
            }
            _ => (bubbles.min_radius, bubbles.max_radius),
        }
    }
}

#[cfg(test)]
#[path = "lane_tests.rs"]
mod lane_tests;
