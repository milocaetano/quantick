//! Tunable windows and spans of the capture core: the native tape, the heat
//! bands, the recorded tape history and the bar timeline. One place for later
//! config wiring.

// Native tape (retention metadata and display projection).

/// Fixed execution window, in milliseconds, before visual aggregation.
pub const NATIVE_TAPE_WINDOW_MS: i64 = 100;

// Heat bands (`history/heat_scale.rs`, the heat painters).

/// Number of discrete magnitude bands the heatmap collapses intensity into:
/// sixteen, so about a dozen sizes of a real book read apart on screen, few
/// enough that per-update jitter does not fragment a band.
pub const HEAT_LEVELS: f32 = 16.0;

/// The lowest ramp position a band with resting size reads at: one band.
pub const PRESENCE_INTENSITY: f32 = 1.0 / HEAT_LEVELS;

// Recorded tape history (`history/openings.rs`).

/// Seven days of supported history plus the current date. WIN trades during
/// the UTC date of its B3 daytime session; this is not an exchange auction flag.
pub(crate) const RECORDED_DATES: i64 = 8;

// Bar timeline (`timeline.rs`).

/// How many recent closed bars decide how much market time the lane shows.
///
/// A median over a short window follows the instrument's rhythm without letting one
/// outlier (a session break, a burst bar) set it.
pub(crate) const RESERVE_SAMPLE_BARS: usize = 8;

/// Market time the lane shows before any bar has closed, in exchange
/// milliseconds. Only the very first bars of a fresh series see it.
pub(crate) const DEFAULT_RESERVE_MS: i64 = 1_000;

/// Shortest window the lane will show, in exchange milliseconds.
///
/// Bar durations are wildly uneven on an activity-sampled series, so the median can
/// collapse right after a busy patch; below a few seconds there is no tape to read.
pub const MIN_LANE_SPAN_MS: i64 = 4_000;
