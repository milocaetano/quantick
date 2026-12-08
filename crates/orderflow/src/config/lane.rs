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
use super::lane_fold::{LaneFold, MarketHold, OldTapeFold, beside_width_px, rail_px};
use super::lane_view::LaneView;
use super::{MAX_BUBBLE_CLUSTER_MS, finite_clamp};
use crate::history::TapeAge;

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
/// Default zoom of the lane's time window: one typical bar's worth of market time.
pub const DEFAULT_LIVE_LANE_ZOOM: f32 = 1.0;
/// Most zoomed-out lane accepted: four typical bars in the same band.
pub const MIN_LIVE_LANE_ZOOM: f32 = 0.25;
/// Most zoomed-in lane accepted: an eighth of a typical bar.
pub const MAX_LIVE_LANE_ZOOM: f32 = 8.0;
/// Least market time, in ms, a zoomed-in lane will show.
pub const MIN_LIVE_LANE_WINDOW_MS: i64 = 200;
/// Most market time, in ms, a zoomed-out lane will show.
pub const MAX_LIVE_LANE_WINDOW_MS: i64 = 1_800_000;
/// The fixed tape windows the lane's menu offers, in exchange milliseconds:
/// round durations, with anything else in the
/// [`MIN_LIVE_LANE_WINDOW_MS`]..=[`MAX_LIVE_LANE_WINDOW_MS`] band reachable
/// through the custom entry.
pub const LANE_WINDOW_PRESETS_MS: [i64; 5] = [10_000, 30_000, 60_000, 120_000, 300_000];
/// Default multiplier applied to the bubble radii inside the live lane.
pub const DEFAULT_LIVE_LANE_RADIUS_SCALE: f32 = 1.0;
/// Bounds accepted for the live lane's radius multiplier.
pub const MIN_LIVE_LANE_RADIUS_SCALE: f32 = 0.25;
pub const MAX_LIVE_LANE_RADIUS_SCALE: f32 = 4.0;

/// The automatic tape window at zoom 1 while bubbles are volume dots, in
/// exchange milliseconds: it follows the zoom, never the bars, so the tape
/// never rescales when a bar closes.
pub const DOT_TAPE_WINDOW_MS: i64 = 15_000;

/// How much market time the tape shows: the one owner of the lane's window.
///
/// [`Auto`](Self::Auto) follows the bars (about one bar's worth of flow, scaled
/// by the zoom) and is the default; [`Fixed`](Self::Fixed) pins market time.
/// The gesture over the tape edits whichever is in force and never switches modes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LaneWindow {
    /// Follows the recent bars' typical duration, scaled by `zoom`.
    Auto {
        /// `1.0` fits about one bar's worth of market time in the band; above
        /// one shows less time, below one more.
        zoom: f32,
    },
    /// A fixed amount of market time, whatever the bars do.
    Fixed {
        /// Exchange milliseconds shown in the band.
        ms: i64,
    },
}

impl Default for LaneWindow {
    fn default() -> Self {
        Self::Auto {
            zoom: DEFAULT_LIVE_LANE_ZOOM,
        }
    }
}

impl LaneWindow {
    /// A window as a human types it: `auto` follows the bars; a duration pins
    /// it (`90s`, `2min`, `2m`, `120000ms`, or bare milliseconds). `None` for
    /// anything else, so a typo is refused rather than guessed. The setter
    /// clamps the value, not this.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        if value == "auto" {
            return Some(Self::default());
        }
        let units = [("ms", 1), ("min", 60_000), ("m", 60_000), ("s", 1_000)];
        let mut found = units
            .iter()
            .filter_map(|(unit, scale)| Some((value.strip_suffix(unit)?, *scale)));
        let (number, scale) = found.next().unwrap_or((value.as_str(), 1));
        let parsed = number.trim().parse::<f64>().ok()?;
        (parsed.is_finite() && parsed > 0.0).then(|| Self::Fixed {
            ms: (parsed * f64::from(scale)).round() as i64,
        })
    }

    pub fn sanitize(&mut self) {
        match self {
            Self::Auto { zoom } => {
                *zoom = finite_clamp(
                    *zoom,
                    MIN_LIVE_LANE_ZOOM,
                    MAX_LIVE_LANE_ZOOM,
                    DEFAULT_LIVE_LANE_ZOOM,
                );
            }
            Self::Fixed { ms } => {
                *ms = (*ms).clamp(MIN_LIVE_LANE_WINDOW_MS, MAX_LIVE_LANE_WINDOW_MS);
            }
        }
    }

    /// Market time the lane shows, given the automatic reference — the recent
    /// bars' typical duration ([`reserved_span_ms`](crate::reserved_span_ms)).
    /// Both modes end in the same clamp to the accepted window range.
    #[must_use]
    pub fn resolve_ms(self, reference_ms: i64) -> i64 {
        let window = match self {
            Self::Auto { zoom } => {
                let zoom = if zoom.is_finite() {
                    zoom.clamp(MIN_LIVE_LANE_ZOOM, MAX_LIVE_LANE_ZOOM)
                } else {
                    DEFAULT_LIVE_LANE_ZOOM
                };
                (reference_ms.max(1) as f64 / f64::from(zoom)).round() as i64
            }
            Self::Fixed { ms } => ms,
        };
        window.clamp(MIN_LIVE_LANE_WINDOW_MS, MAX_LIVE_LANE_WINDOW_MS)
    }

    /// The factor the clustering window is divided by (reference over resolved
    /// window), so a cluster covers a constant distance on screen.
    #[must_use]
    fn cluster_scale(self, reference_ms: i64) -> f64 {
        reference_ms.max(1) as f64 / self.resolve_ms(reference_ms).max(1) as f64
    }

    /// Apply a multiplicative zoom gesture: `> 1` shows less market time, `< 1`
    /// more. Never changes the mode.
    pub fn zoom_by(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        match self {
            Self::Auto { zoom } => *zoom *= factor,
            Self::Fixed { ms } => {
                *ms = ((*ms as f64 / f64::from(factor)).round() as i64)
                    .clamp(MIN_LIVE_LANE_WINDOW_MS, MAX_LIVE_LANE_WINDOW_MS);
            }
        }
    }
}

/// A duration as a trader reads it: `8 s`, `1 min`, `1 min 30 s`, `250 ms`.
///
/// Milliseconds only below a second; zero seconds are dropped past a minute.
#[must_use]
pub fn format_window_ms(ms: i64) -> String {
    let ms = ms.max(0);
    if ms < 1_000 {
        return format!("{ms} ms");
    }
    let seconds = ms / 1_000;
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    match (minutes, seconds) {
        (0, seconds) => format!("{seconds} s"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

/// Share of the lane's own window a print must fall behind before the axis
/// says so: a share because the window is the trader's setting, and a sixth so
/// an ordinary lull does not light the caption.
const LANE_LAG_LABEL_SHARE: f64 = 1.0 / 6.0;

/// Shortest silence the axis will call a silence, whatever the window: at the
/// 200 ms window a sixth is under the gap between two ordinary prints.
const MIN_LANE_LAG_MS: i64 = 1_000;

/// What the axis under the tape says about how old its newest mark is, or
/// `None` while the tape is current enough that saying anything is noise.
///
/// The caller decides whether to ask: a pane drawing only the depth map has no
/// missing bubbles and must not be handed an age. The lane's edge follows the
/// newer of the book and print clocks, so a book running ahead can empty the
/// tape while prints still trade; this caption keeps that from reading as a
/// still market.
#[must_use]
pub fn lane_lag_label(window_ms: i64, tape_age: Option<TapeAge>) -> Option<String> {
    // Nothing printed since the tape started watching: no mark to be late, and
    // no window threshold applies.
    let age = match tape_age? {
        TapeAge::NothingYet(watched) => {
            return Some(format!("no print for {}", format_window_ms(watched)));
        }
        TapeAge::Behind(age) => age,
    };
    let window = window_ms.max(1);
    #[allow(clippy::cast_precision_loss)]
    let share_floor = (window as f64 * LANE_LAG_LABEL_SHARE) as i64;
    if age <= share_floor.max(MIN_LANE_LAG_MS) {
        return None;
    }
    // Past the window no bubble is left on the tape, so the wording stops
    // pointing at one. Strictly past: the lane spans `[now - window, now]`, so
    // at exactly the window the mark is still on the leftmost pixel.
    if age > window {
        return Some(format!("no print for {}", format_window_ms(age)));
    }
    Some(format!("last print {} back", format_window_ms(age)))
}

/// Clock steps the tape's axis labels on, finest first, in milliseconds.
const LANE_TICK_STEPS_MS: [i64; 15] = [
    100, 200, 500, 1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000,
    900_000, 1_800_000,
];

/// The instants the tape's clock labels sit on: multiples of the finest
/// step in `LANE_TICK_STEPS_MS` that puts at most `max_labels` of them in
/// `[end_ms - window_ms, end_ms]`, oldest first. Empty when nothing fits.
#[must_use]
pub fn lane_time_ticks(end_ms: i64, window_ms: i64, max_labels: usize) -> Vec<i64> {
    if window_ms <= 0 || max_labels == 0 {
        return Vec::new();
    }
    let start_ms = end_ms.saturating_sub(window_ms);
    // The first multiple of `step` at or after the window's start.
    let first_at = |step: i64| {
        let floor = start_ms.div_euclid(step) * step;
        if floor < start_ms {
            floor + step
        } else {
            floor
        }
    };
    let ticks = |step: i64| (first_at(step)..=end_ms).step_by(usize::try_from(step).unwrap_or(1));
    LANE_TICK_STEPS_MS
        .into_iter()
        .find(|step| ticks(*step).nth(max_labels).is_none())
        .map(|step| ticks(step).collect())
        .unwrap_or_default()
}

/// How a tape window reads in a menu. Given the automatic reference
/// `reference_ms`, the automatic entry also states the duration it resolves to.
#[must_use]
pub fn lane_window_label(window: LaneWindow, reference_ms: Option<i64>) -> String {
    match window {
        LaneWindow::Auto { .. } => reference_ms.map_or_else(
            || "auto".to_owned(),
            |reference| {
                format!(
                    "auto (≈ {})",
                    format_window_ms(window.resolve_ms(reference))
                )
            },
        ),
        LaneWindow::Fixed { ms } => format_window_ms(ms),
    }
}

/// The windows a hand picks from, in the order every picker lists them: following
/// the bars, then the presets.
#[must_use]
pub fn lane_window_options() -> [LaneWindow; LANE_WINDOW_PRESETS_MS.len() + 1] {
    let mut options = [LaneWindow::default(); LANE_WINDOW_PRESETS_MS.len() + 1];
    for (option, ms) in options[1..].iter_mut().zip(LANE_WINDOW_PRESETS_MS) {
        *option = LaneWindow::Fixed { ms };
    }
    options
}

/// Whether a menu entry names the window already in force. Two `Auto`s match
/// whatever their zoom; two `Fixed`s must name the same duration.
#[must_use]
pub fn same_lane_window(current: LaneWindow, option: LaneWindow) -> bool {
    match (current, option) {
        (LaneWindow::Auto { .. }, LaneWindow::Auto { .. }) => true,
        (LaneWindow::Fixed { ms: current }, LaneWindow::Fixed { ms: option }) => current == option,
        _ => false,
    }
}

/// What a click on `option` asks for while `shown` is on screen and `filed` is
/// the asset's setting: the option, filed even when already in force. Only
/// `auto` while both already follow the bars asks for nothing, so the zoom
/// survives. Every picker, the named call included, answers through this rule.
#[must_use]
pub fn lane_window_pick(
    shown: LaneWindow,
    filed: LaneWindow,
    option: LaneWindow,
) -> Option<LaneWindow> {
    let auto = |window| matches!(window, LaneWindow::Auto { .. });
    let auto_again = auto(option) && auto(shown) && auto(filed);
    (!auto_again).then_some(option)
}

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
    /// book, read exactly from the synchronized book while it is current. A
    /// look that never set it follows [`depth_time_averaging`](Self::depth_time_averaging).
    pub forward_book_preview: bool,
    /// The tape draws the best ask and bid as bold stepped lines from the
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
    /// The side a drag past its threshold would close, shown over the stored view
    /// until the release writes it. Runtime only, like the hold.
    pub drag_close: Option<LaneView>,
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
            LaneView::CandlesOnly => rail_px(chart_width),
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
mod tests {
    use super::*;
    use crate::config::DEFAULT_BUBBLE_CLUSTER_MS;

    /// One duration, one wording. The tape's axis and the menu that sets its
    /// window sit a hand's width apart, so "1.5 min" under the tape while the
    /// menu reads "1 min 30 s" is two languages for one number.
    #[test]
    fn the_lane_axis_reads_its_window_in_a_human_unit() {
        assert_eq!(format_window_ms(800), "800 ms");
        assert_eq!(format_window_ms(8_000), "8 s");
        assert_eq!(format_window_ms(90_000), "1 min 30 s");
        assert_eq!(format_window_ms(120_000), "2 min");
        assert_eq!(format_window_ms(-1), "0 ms");
    }

    /// A window reads what a human would type, and refuses everything else
    /// rather than guessing.
    #[test]
    fn a_window_reads_durations_and_refuses_nonsense() {
        assert_eq!(LaneWindow::parse("auto"), Some(LaneWindow::default()));
        assert_eq!(LaneWindow::parse("  AUTO "), Some(LaneWindow::default()));
        for (typed, ms) in [
            ("15s", 15_000),
            ("90s", 90_000),
            ("1min", 60_000),
            ("2min", 120_000),
            ("2m", 120_000),
            ("1.5min", 90_000),
            ("120000ms", 120_000),
            ("120000", 120_000),
        ] {
            assert_eq!(
                LaneWindow::parse(typed),
                Some(LaneWindow::Fixed { ms }),
                "{typed}"
            );
        }
        for refused in ["", "soon", "2 hours", "-5s", "0", "0s", "NaN", "infs"] {
            assert_eq!(LaneWindow::parse(refused), None, "{refused}");
        }
    }

    /// Volume dots on the candles stay small, so the candle is what reads
    /// there: the largest radius is a share of the style's, never under the
    /// smallest. The tape keeps the full range.
    #[test]
    fn candle_dots_are_small_and_tape_dots_are_not() {
        use crate::config::CANDLE_DOT_RADIUS_SHARE;
        assert_eq!(CANDLE_DOT_RADIUS_SHARE, 0.4);
        let lane = LiveLaneStyle::default();
        let bubbles = BubbleStyle {
            min_radius: 2.0,
            max_radius: 15.0,
            ..BubbleStyle::default()
        };
        assert_eq!(lane.pane_radii(&bubbles, false, true), (2.0, 6.0));
        assert_eq!(lane.pane_radii(&bubbles, true, true), (2.0, 15.0));
        assert_eq!(lane.pane_radii(&bubbles, false, false), (2.0, 15.0));
        let fat_min = BubbleStyle {
            min_radius: 9.0,
            ..bubbles
        };
        assert_eq!(lane.pane_radii(&fat_min, false, true), (9.0, 9.0));
    }

    /// The lane is a pane of the chart, so its width is a share of the chart
    /// and nothing else — the candle zoom has no say in it at all.
    #[test]
    fn the_lane_takes_a_share_of_the_chart_and_never_more_than_the_ceiling() {
        let lane = LiveLaneStyle::default();
        assert!((lane.resolved_width_px(1_000.0) - 350.0).abs() < 0.01);
        assert!((lane.resolved_width_px(600.0) - 210.0).abs() < 0.01);

        // A wider share takes more of the same chart, up to the ceiling.
        let wide = LiveLaneStyle {
            width_share: 0.99,
            ..LiveLaneStyle::default()
        };
        let mut capped = wide.clone();
        capped.sanitize();
        assert_eq!(capped.width_share, MAX_LIVE_LANE_SHARE);
        let ceiling = 1_000.0 * MAX_LIVE_LANE_SHARE;
        assert!((capped.resolved_width_px(1_000.0) - ceiling).abs() < 0.01);
        // Even unsanitized input cannot reach past the ceiling.
        assert!(wide.resolved_width_px(1_000.0) <= ceiling + 0.01);

        // Degenerate charts get no lane rather than a width the layout would
        // have to invent a meaning for.
        assert_eq!(lane.resolved_width_px(f32::NAN), 0.0);
        assert_eq!(lane.resolved_width_px(0.0), 0.0);
        // A tiny share stays a band rather than a hairline...
        let sliver = LiveLaneStyle {
            width_share: MIN_LIVE_LANE_SHARE,
            ..LiveLaneStyle::default()
        };
        assert!(sliver.resolved_width_px(200.0) >= MIN_LIVE_LANE_WIDTH_PX);
        // ...unless the chart itself is smaller than the floor, where the cap
        // wins and the tape still leaves history half the window.
        assert!((sliver.resolved_width_px(20.0) - 10.0).abs() < 0.01);
    }

    /// The lane's own zoom: same band, a different amount of market time in
    /// it. Zooming out has to aggregate as well as compress, or the crowd it
    /// creates is unreadable.
    #[test]
    fn the_lane_zoom_scales_the_window_and_the_clustering_with_it() {
        let reference = 8_000; // a typical bar of eight seconds
        let default = LiveLaneStyle {
            cluster_ms: Some(100),
            ..LiveLaneStyle::default()
        };
        assert_eq!(default.window_ms(reference), 8_000);
        assert_eq!(
            default.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            100
        );

        // Zoomed out: four times the market time in the same band, and a
        // cluster four times as long — so a cluster keeps its width on screen.
        let out = LiveLaneStyle {
            window: LaneWindow::Auto { zoom: 0.25 },
            ..default.clone()
        };
        assert_eq!(out.window_ms(reference), 32_000);
        assert_eq!(
            out.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            400
        );

        // Zoomed in: a quarter of the time, a quarter of the window.
        let into = LiveLaneStyle {
            window: LaneWindow::Auto { zoom: 4.0 },
            ..default.clone()
        };
        assert_eq!(into.window_ms(reference), 2_000);
        assert_eq!(
            into.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            25
        );

        // Raw is a choice, not a size: it survives every zoom.
        let raw = LiveLaneStyle {
            cluster_ms: Some(0),
            window: LaneWindow::Auto {
                zoom: MIN_LIVE_LANE_ZOOM,
            },
            ..LiveLaneStyle::default()
        };
        assert_eq!(
            raw.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            0
        );

        // Bounds hold whatever the bars did: a session-long reference cannot
        // turn the tape into a second chart, and a burst cannot make it an
        // instant wide.
        let out = LiveLaneStyle {
            window: LaneWindow::Auto {
                zoom: MIN_LIVE_LANE_ZOOM,
            },
            ..LiveLaneStyle::default()
        };
        assert_eq!(out.window_ms(i64::MAX), MAX_LIVE_LANE_WINDOW_MS);
        let into = LiveLaneStyle {
            window: LaneWindow::Auto {
                zoom: MAX_LIVE_LANE_ZOOM,
            },
            ..LiveLaneStyle::default()
        };
        assert_eq!(into.window_ms(1), MIN_LIVE_LANE_WINDOW_MS);
        assert_eq!(into.effective_cluster_ms(1, 8_000), 1);
    }

    /// A pinned window is a window like any other: it resolves whatever the
    /// bars do, and the clustering scales with it exactly as the zoom's does.
    /// Without that second half a two-minute tape draws two minutes of prints
    /// at a tape's density, which is a smear.
    #[test]
    fn a_pinned_window_ignores_the_bars_and_clusters_like_the_width_it_is() {
        let reference = 8_000; // a typical bar of eight seconds
        let pinned = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: 120_000 },
            cluster_ms: Some(100),
            ..LiveLaneStyle::default()
        };
        // Two minutes is two minutes, whatever the bars are doing...
        assert_eq!(pinned.window_ms(reference), 120_000);
        assert_eq!(pinned.window_ms(1), 120_000);
        assert_eq!(pinned.window_ms(600_000), 120_000);
        // ...and fifteen times the automatic window gathers fifteen times the
        // market time into each mark.
        assert_eq!(
            pinned.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            1_500
        );
        // Past the clustering ceiling the scaling stops rather than running
        // away: a mark may gather a crowd, never a whole tape.
        let widest = LiveLaneStyle {
            window: LaneWindow::Fixed {
                ms: MAX_LIVE_LANE_WINDOW_MS,
            },
            ..pinned.clone()
        };
        assert_eq!(
            widest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            MAX_BUBBLE_CLUSTER_MS
        );
        let modest = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: 16_000 },
            ..pinned.clone()
        };
        assert_eq!(
            modest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            200,
            "twice the automatic window, twice the cluster"
        );
        // A narrower pinned window buys detail, the same way zooming in does.
        let narrow = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: 4_000 },
            ..pinned.clone()
        };
        assert_eq!(
            narrow.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            50
        );
        // A wider tape always gathers more than a narrower one — the property
        // the numbers above are examples of.
        assert!(
            modest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference)
                > narrow.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference)
        );
        // Raw is a choice, not a size: it survives a pinned window too.
        let raw = LiveLaneStyle {
            cluster_ms: Some(0),
            ..pinned
        };
        assert_eq!(
            raw.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
            0
        );

        // Absurd durations are clamped to what the tape can draw, both ends.
        let mut wild = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: i64::MAX },
            ..LiveLaneStyle::default()
        };
        wild.sanitize();
        assert_eq!(
            wild.window,
            LaneWindow::Fixed {
                ms: MAX_LIVE_LANE_WINDOW_MS
            }
        );
        let mut tiny = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: 0 },
            ..LiveLaneStyle::default()
        };
        tiny.sanitize();
        assert_eq!(
            tiny.window,
            LaneWindow::Fixed {
                ms: MIN_LIVE_LANE_WINDOW_MS
            }
        );
    }

    /// The gesture over the tape edits whichever language the window is in,
    /// and never swaps the language underneath the trader.
    #[test]
    fn a_zoom_gesture_never_changes_which_mode_the_tape_is_in() {
        let mut following = LaneWindow::default();
        following.zoom_by(2.0);
        assert_eq!(following, LaneWindow::Auto { zoom: 2.0 });

        let mut pinned = LaneWindow::Fixed { ms: 60_000 };
        pinned.zoom_by(2.0);
        assert_eq!(
            pinned,
            LaneWindow::Fixed { ms: 30_000 },
            "zooming in halves the pinned window; it does not return to automatic"
        );
        pinned.zoom_by(0.5);
        assert_eq!(pinned, LaneWindow::Fixed { ms: 60_000 });

        // A pinned window cannot be dragged out of the drawable range.
        let mut floor = LaneWindow::Fixed {
            ms: MIN_LIVE_LANE_WINDOW_MS,
        };
        floor.zoom_by(1_000.0);
        assert_eq!(
            floor,
            LaneWindow::Fixed {
                ms: MIN_LIVE_LANE_WINDOW_MS
            }
        );

        // A meaningless gesture is refused rather than applied as garbage.
        let mut untouched = LaneWindow::Fixed { ms: 60_000 };
        untouched.zoom_by(f32::NAN);
        untouched.zoom_by(0.0);
        untouched.zoom_by(-1.0);
        assert_eq!(untouched, LaneWindow::Fixed { ms: 60_000 });
    }

    /// An empty tape has two possible meanings and only one of them is
    /// "nothing is trading". The axis has to separate them.
    ///
    /// The lane's right edge follows the newer of the book clock and the print
    /// clock; only prints draw bubbles. So a book running ahead of the tape
    /// puts every bubble left of the edge, and past the whole window puts none
    /// of them on the tape — while the prints themselves are still on the
    /// chart, in the slot of the bar they happened in. A scalper reading an
    /// empty tape as a still market is reading a delivery gap as a fact about
    /// the market, which is the expensive kind of wrong.
    #[test]
    fn the_axis_says_how_old_the_newest_mark_is() {
        let behind = |ms| Some(TapeAge::Behind(ms));
        // Current: nothing to say. Not "0 s behind" — a tape that is on the
        // edge must not carry a caption about being late.
        assert_eq!(lane_lag_label(30_000, None), None);
        // Under the threshold: an ordinary lull, and the axis stays quiet.
        assert_eq!(lane_lag_label(30_000, behind(3_000)), None);
        // Visibly behind, but the newest mark is still on the tape, so the
        // wording points at the mark the reader can find.
        assert_eq!(
            lane_lag_label(30_000, behind(6_000)),
            Some("last print 6 s back".to_owned())
        );
        // Exactly one window behind, the mark sits on the tape's leftmost
        // pixel — still there, so the wording must still point at it. Only
        // past the window does the tape genuinely hold nothing.
        assert_eq!(
            lane_lag_label(30_000, behind(30_000)),
            Some("last print 30 s back".to_owned())
        );
        assert_eq!(
            lane_lag_label(30_000, behind(30_001)),
            Some("no print for 30 s".to_owned())
        );

        // The floor follows the window, because "behind" is relative to what
        // the tape is showing: four seconds is most of a four-second tape and
        // invisible on a two-minute one.
        assert_eq!(
            lane_lag_label(4_000, behind(4_000)),
            Some("last print 4 s back".to_owned())
        );
        assert_eq!(lane_lag_label(120_000, behind(4_000)), None);
        assert_eq!(lane_lag_label(120_000, behind(17_000)), None);
        assert_eq!(
            lane_lag_label(120_000, behind(30_000)),
            Some("last print 30 s back".to_owned())
        );

        // …but never below a second, whatever the share works out to. The
        // tape zooms to MIN_LIVE_LANE_WINDOW_MS, where a sixth is 33 ms — less
        // than the gap between two ordinary prints, so a share-only floor
        // would light the caption permanently on a perfectly current tape.
        assert_eq!(lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(285)), None);
        assert_eq!(lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(900)), None);
        assert_eq!(
            lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(1_500)),
            Some("no print for 1 s".to_owned()),
            "a second and a half of silence on a 200 ms tape is a real hole"
        );

        // Nothing has printed at all. There is no mark to be late, so no
        // window threshold applies and the wording never sends the reader
        // looking for a bubble. This is the state every restart and every
        // symbol switch during a quiet stretch lands in — the chart opened at
        // lunch, which is the report this whole branch came from.
        assert_eq!(
            lane_lag_label(30_000, Some(TapeAge::NothingYet(4_000))),
            Some("no print for 4 s".to_owned())
        );
        assert_eq!(
            lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, Some(TapeAge::NothingYet(90_000))),
            Some("no print for 1 min 30 s".to_owned()),
            "an empty tape is worth saying at any zoom"
        );

        // A degenerate window must not divide the label by zero or claim a
        // current tape is late.
        assert_eq!(lane_lag_label(0, None), None);
        assert_eq!(
            lane_lag_label(0, behind(5_000)),
            Some("no print for 5 s".to_owned())
        );
    }

    /// A menu that offers "auto" against "30 s" is asking the trader to
    /// compare durations, so the automatic entry has to state the one it
    /// currently amounts to.
    #[test]
    fn the_automatic_entry_states_the_duration_it_currently_works_out_to() {
        let following = LaneWindow::default();
        assert_eq!(lane_window_label(following, Some(8_000)), "auto (≈ 8 s)");
        assert_eq!(
            lane_window_label(following, Some(90_000)),
            "auto (≈ 1 min 30 s)"
        );
        // With no bars to measure, it names the policy rather than inventing
        // a number.
        assert_eq!(lane_window_label(following, None), "auto");
        // A zoomed automatic window reports what it shows, not the reference.
        let zoomed = LaneWindow::Auto { zoom: 4.0 };
        assert_eq!(lane_window_label(zoomed, Some(8_000)), "auto (≈ 2 s)");

        for (ms, expected) in [
            (250, "250 ms"),
            (15_000, "15 s"),
            (60_000, "1 min"),
            (120_000, "2 min"),
            (300_000, "5 min"),
        ] {
            assert_eq!(
                lane_window_label(LaneWindow::Fixed { ms }, Some(8_000)),
                expected
            );
        }
        // Every preset the menu offers reads as the round number it was
        // chosen as.
        for ms in LANE_WINDOW_PRESETS_MS {
            let label = lane_window_label(LaneWindow::Fixed { ms }, Some(8_000));
            assert!(!label.contains("ms"), "{label} is not how a trader says it");
        }

        // Selecting the automatic entry while already following the bars must
        // not reset a zoom the trader set; a preset only matches its own
        // duration.
        assert!(same_lane_window(zoomed, LaneWindow::default()));
        assert!(same_lane_window(
            LaneWindow::Fixed { ms: 60_000 },
            LaneWindow::Fixed { ms: 60_000 }
        ));
        assert!(!same_lane_window(
            LaneWindow::Fixed { ms: 60_000 },
            LaneWindow::Fixed { ms: 30_000 }
        ));
        assert!(!same_lane_window(zoomed, LaneWindow::Fixed { ms: 60_000 }));
    }

    /// `auto` while following the bars and filed so keeps its zoom; a fixed window
    /// in force is still filed, and a different window is always asked for.
    #[test]
    fn only_auto_while_following_the_bars_picks_nothing() {
        let (auto, zoomed) = (LaneWindow::default(), LaneWindow::Auto { zoom: 4.0 });
        let minute = LaneWindow::Fixed { ms: 60_000 };
        assert_eq!(lane_window_pick(zoomed, auto, auto), None);
        assert_eq!(lane_window_pick(zoomed, zoomed, auto), None);
        assert_eq!(lane_window_pick(minute, minute, minute), Some(minute));
        assert_eq!(lane_window_pick(zoomed, auto, minute), Some(minute));
        assert_eq!(lane_window_pick(minute, minute, auto), Some(auto));
    }

    /// The setting decides, not the view: a tape the wheel or a call navigated to
    /// `auto` over a filed fixed window files `auto` when it is picked, and a
    /// navigated fixed window over a filed `auto` moves back to following the bars.
    #[test]
    fn picking_auto_files_it_over_a_filed_fixed_window() {
        let (auto, zoomed) = (LaneWindow::default(), LaneWindow::Auto { zoom: 2.0 });
        let minute = LaneWindow::Fixed { ms: 60_000 };
        assert_eq!(lane_window_pick(zoomed, minute, auto), Some(auto));
        assert_eq!(lane_window_pick(auto, minute, auto), Some(auto));
        assert_eq!(lane_window_pick(minute, auto, auto), Some(auto));
    }

    /// Every preset written before the tape had a window mode says "follow the
    /// bars" by saying nothing, and has to keep drawing what it drew.
    #[test]
    fn a_file_from_before_the_mode_existed_opens_exactly_as_it_did() {
        let old: LiveLaneStyle = toml::from_str(
            "width_share = 0.4\ntime_zoom = 2.0\nradius_scale = 1.5\nshow_marks = false\n",
        )
        .unwrap();
        assert_eq!(old.window, LaneWindow::Auto { zoom: 2.0 });
        assert_eq!(
            old.window_ms(8_000),
            4_000,
            "the same window it always drew"
        );
        assert!((old.width_share - 0.4).abs() < 1e-6);
        assert!(!old.show_marks);
        // A file that never named the tape's layers gets the tape's defaults —
        // there is nothing to inherit from any more.
        assert!(
            old.enabled,
            "a file from before the switch opens with a tape"
        );
        assert!(old.show_depth && old.show_aggressions);

        // A file that said `false` said it on purpose, and is still obeyed —
        // the one thing the switch to a plain `bool` may not quietly discard.
        let chosen: LiveLaneStyle =
            toml::from_str("show_depth = false\nshow_aggressions = false\nenabled = false\n")
                .unwrap();
        assert!(!chosen.show_depth, "an explicit no stays a no");
        assert!(!chosen.show_aggressions);
        assert!(!chosen.enabled, "and a tape put away stays away");

        // A file this build writes round-trips, in both languages.
        for window in [
            LaneWindow::default(),
            LaneWindow::Auto { zoom: 0.5 },
            LaneWindow::Fixed { ms: 120_000 },
        ] {
            let style = LiveLaneStyle {
                window,
                enabled: false,
                show_depth: false,
                show_aggressions: true,
                ..LiveLaneStyle::default()
            };
            let text = toml::to_string(&style).unwrap();
            assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), style);
        }

        // Pinning parks the zoom at its default rather than hoarding the last
        // one: "automatic" means the bars decide, not that a multiplier is
        // waiting to reappear.
        let pinned = LiveLaneStyle {
            window: LaneWindow::Fixed { ms: 60_000 },
            ..LiveLaneStyle::default()
        };
        let text = toml::to_string(&pinned).unwrap();
        assert!(text.contains("window_ms = 60000"), "{text}");
        assert!(text.contains("time_zoom = 1.0"), "{text}");
    }

    #[test]
    fn the_lane_overrides_only_what_it_was_given() {
        let bubbles = BubbleStyle::default();
        let tuned = LiveLaneStyle {
            cluster_ms: Some(50),
            radius_scale: 2.0,
            ..LiveLaneStyle::default()
        };
        assert_eq!(
            tuned.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, 8_000),
            50
        );
        let (min, max) = tuned.scaled_radii(&bubbles);
        assert!((min - bubbles.min_radius * 2.0).abs() < 1e-4);
        assert!((max - bubbles.max_radius * 2.0).abs() < 1e-4);
        // Even an absurd scale stays inside the radius bounds the renderer
        // was built for, and never inverts the range.
        let huge = LiveLaneStyle {
            radius_scale: MAX_LIVE_LANE_RADIUS_SCALE,
            ..LiveLaneStyle::default()
        };
        let (min, max) = huge.scaled_radii(&BubbleStyle {
            min_radius: MAX_BUBBLE_MIN_RADIUS,
            max_radius: MAX_BUBBLE_MAX_RADIUS,
            ..BubbleStyle::default()
        });
        assert!(min <= max);
        assert!(max <= MAX_BUBBLE_MAX_RADIUS);
        assert!(min <= MAX_BUBBLE_MIN_RADIUS);
    }

    /// Tape only: the tape is the whole pane, whatever share was asked for,
    /// and a tape that is switched off still reserves nothing.
    #[test]
    fn a_tape_only_lane_takes_the_whole_chart() {
        let tape_only = LiveLaneStyle {
            tape_only: true,
            width_share: MIN_LIVE_LANE_SHARE,
            ..LiveLaneStyle::default()
        };
        assert_eq!(tape_only.resolved_width_px(1_000.0), 1_000.0);
        assert_eq!(tape_only.resolved_width_px(0.0), 0.0);
        assert_eq!(tape_only.resolved_width_px(f32::NAN), 0.0);
        let off = LiveLaneStyle {
            enabled: false,
            ..tape_only
        };
        assert_eq!(off.resolved_width_px(1_000.0), 0.0);
        // Off, the lane keeps its share.
        let normal = LiveLaneStyle::default();
        assert!(!normal.tape_only, "off until someone asks");
        assert!((normal.resolved_width_px(1_000.0) - 350.0).abs() < 0.01);
    }

    /// A pane that never asked for tape only writes the file it always
    /// wrote; one that did reads it back.
    #[test]
    fn tape_only_is_saved_only_when_on() {
        let text = toml::to_string(&LiveLaneStyle::default()).unwrap();
        assert!(!text.contains("tape_only"), "{text}");
        let old: LiveLaneStyle = toml::from_str(
            "width_share = 0.35
",
        )
        .unwrap();
        assert!(!old.tape_only);
        let on = LiveLaneStyle {
            tape_only: true,
            ..LiveLaneStyle::default()
        };
        let text = toml::to_string(&on).unwrap();
        assert!(text.contains("tape_only = true"), "{text}");
        assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), on);
    }

    /// The native tape is how the tape is processed, not how much of the pane
    /// it takes: beside the candles it keeps its share of the chart, and only
    /// tape only claims the whole canvas. Tape only implies the native tape,
    /// so the full-width pane keeps drawing exactly what it drew.
    #[test]
    fn a_native_tape_beside_the_candles_keeps_its_share_of_the_chart() {
        let ordinary = LiveLaneStyle::default();
        assert!(!ordinary.native_tape, "off until someone asks");
        assert!(!ordinary.native());
        let beside = LiveLaneStyle {
            native_tape: true,
            ..LiveLaneStyle::default()
        };
        assert!(beside.native());
        assert!(!beside.tape_only);
        assert!(
            (beside.resolved_width_px(1_000.0) - 350.0).abs() < 0.01,
            "the candles keep the rest of the chart"
        );
        let full = LiveLaneStyle {
            tape_only: true,
            ..LiveLaneStyle::default()
        };
        assert!(full.native(), "tape only is always the native tape");
        assert_eq!(full.resolved_width_px(1_000.0), 1_000.0);
        let off = LiveLaneStyle {
            enabled: false,
            ..beside
        };
        assert_eq!(off.resolved_width_px(1_000.0), 0.0);
    }

    /// A pane that never asked for the native tape writes the file it always
    /// wrote; one that did reads it back, and a file from before the switch
    /// opens without it.
    #[test]
    fn native_tape_is_saved_only_when_on() {
        let text = toml::to_string(&LiveLaneStyle::default()).unwrap();
        assert!(!text.contains("native_tape"), "{text}");
        let old: LiveLaneStyle = toml::from_str("tape_only = true\n").unwrap();
        assert!(!old.native_tape, "tape only never writes the native switch");
        assert!(old.native(), "yet it still processes the tape natively");
        let on = LiveLaneStyle {
            native_tape: true,
            ..LiveLaneStyle::default()
        };
        let text = toml::to_string(&on).unwrap();
        assert!(text.contains("native_tape = true"), "{text}");
        assert!(!text.contains("tape_only"), "{text}");
        assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), on);
    }

    /// The tape's own clock labels: round instants inside the window, on the
    /// finest step that fits the room, newest last.
    #[test]
    fn tape_time_ticks_fall_on_round_instants_inside_the_window() {
        // 15 s ending at 100.5 s, room for four labels: every 5 s.
        assert_eq!(
            lane_time_ticks(100_500, 15_000, 4),
            vec![90_000, 95_000, 100_000]
        );
        // More room, a finer step.
        assert_eq!(
            lane_time_ticks(100_500, 15_000, 8),
            vec![
                86_000, 88_000, 90_000, 92_000, 94_000, 96_000, 98_000, 100_000
            ]
        );
        // A window edge on a round instant is labelled, and counts.
        assert_eq!(lane_time_ticks(60_000, 60_000, 2), vec![0, 60_000]);
        // Nothing to label.
        assert!(lane_time_ticks(100_000, 0, 4).is_empty());
        assert!(lane_time_ticks(100_000, 15_000, 0).is_empty());
    }

    /// A look saved before the strip preview had its own switch: depth
    /// averaging on meant the strip showed the current book, and it still
    /// does. Averaging off and no switch keeps the strip empty (WIN), an
    /// explicit switch wins either way, and an absent switch stays absent.
    #[test]
    fn an_absent_forward_preview_follows_depth_averaging() {
        let old: LiveLaneStyle = toml::from_str("depth_time_averaging = true\n").unwrap();
        assert!(old.forward_book_preview, "the trader's saved BTC look");
        let quiet: LiveLaneStyle = toml::from_str("native_tape = true\n").unwrap();
        assert!(
            !quiet.forward_book_preview,
            "a WIN look keeps the strip empty"
        );
        for averaging in [false, true] {
            for explicit in [false, true] {
                let text = format!(
                    "depth_time_averaging = {averaging}\nforward_book_preview = {explicit}\n"
                );
                let style: LiveLaneStyle = toml::from_str(&text).unwrap();
                assert_eq!(style.forward_book_preview, explicit, "{text}");
                let again = toml::to_string(&style).unwrap();
                assert_eq!(toml::from_str::<LiveLaneStyle>(&again).unwrap(), style);
            }
        }
        let rewritten = toml::to_string(&old).unwrap();
        assert!(!rewritten.contains("forward_book_preview"), "{rewritten}");
        assert_eq!(toml::from_str::<LiveLaneStyle>(&rewritten).unwrap(), old);
    }
}
