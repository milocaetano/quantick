//! How much market time the live lane's tape shows: [`LaneWindow`], the
//! presets a menu offers, and the labels and axis ticks that read it.
//!
//! Time only: no pixel, colour or style type lives here.

use crate::config::finite_clamp;
use crate::history::TapeAge;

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
    pub(crate) fn cluster_scale(self, reference_ms: i64) -> f64 {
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
