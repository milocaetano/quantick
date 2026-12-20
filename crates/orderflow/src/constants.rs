//! Tunable cadences and windows of the crate-root modules: the engine and
//! the tape view. One place for later config wiring; the capture core keeps
//! its own in `quantick_orderflow_core::constants`, the projection in
//! `projection/constants.rs`, and `config/` keeps each render tunable beside
//! the setting it shapes.

use std::time::Duration;

pub(crate) use quantick_orderflow_core::constants::NATIVE_TAPE_WINDOW_MS;
pub use quantick_orderflow_core::constants::{HEAT_LEVELS, PRESENCE_INTENSITY};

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

// Tape view (`tape_view.rs`).

/// How far the window may reach before the first retained print, as a share
/// of itself, when the tape is panned to the start of its history. The
/// boundary then sits inside the tape, labelled, instead of scrolling out of view.
pub const RETAINED_EDGE_SHARE: f64 = 0.5;
