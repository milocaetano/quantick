//! Tunable cadences, windows and spans of the crate-root modules: the engine,
//! the native tape, the recorded tape history, the tape view and the bar
//! timeline. One place for later config wiring; the projection keeps its own
//! in `projection/constants.rs`, and `config/` keeps each render tunable
//! beside the setting it shapes.

use std::time::Duration;

// Engine (`engine.rs`, `engine_pending.rs`) and its worker (`book_worker.rs`).

/// Minimum interval between the book worker's asks for the finished half of
/// the chart on new history.
///
/// New history or a bar-boundary change alone leaves the settled half as it
/// was built until the worker asks for fresh data; this cadence coalesces a
/// burst. A new view rebuilds at once, and the live half ignores it.
pub const PROJECTION_INTERVAL: Duration = Duration::from_millis(220);

/// The longest a drag along the time axis is answered with the last frame:
/// a pan rebuilds the settled half at most this often, not once per frame.
/// Goes away once a window without the newest bar reads its last bar from
/// blocks ([`crate::BookEngine::pan_held`]): today a full-depth rebuild per
/// drag frame costs the worker five times what the hold does.
pub const PAN_INTERVAL: Duration = Duration::from_millis(100);

/// Maximum raw book levels per side copied into a published
/// [`crate::engine::BookLadder`]. Bounds the per-batch copy in
/// [`crate::engine::BookEngine::published`] and the memory the UI clones per
/// frame; history still captures deeper levels.
pub const LADDER_LEVELS_PER_SIDE: usize = 128;

/// The typical bar duration, in exchange milliseconds, a pending tape sizes
/// its lane window from when the request carries none. The view reads the same
/// value as its immediate tape's price-range window and as its tape-bounds
/// fallback while no frame has a live edge; the three must agree, so this is
/// their single owner.
pub const PENDING_LANE_REFERENCE_MS: i64 = 15_000;

// Native tape (retention metadata and display projection).

/// Fixed execution window, in milliseconds, before visual aggregation.
pub(crate) const NATIVE_TAPE_WINDOW_MS: i64 = 100;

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

// Tape view (`tape_view.rs`).

/// How far the window may reach before the first retained print, as a share
/// of itself, when the tape is panned to the start of its history. The
/// boundary then sits inside the tape, labelled, instead of scrolling out of view.
pub const RETAINED_EDGE_SHARE: f64 = 0.5;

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
pub(crate) const MIN_LANE_SPAN_MS: i64 = 4_000;
