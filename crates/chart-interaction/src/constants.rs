//! Tunable gesture thresholds of the interaction owners. One place for later
//! config wiring.

// Tape drag (`tape_drag.rs`).

/// Travel, in screen pixels, before the hand's initial direction can be
/// distinguished from a click.
pub(crate) const DRAG_JUDGED_AFTER_PX: f32 = 6.0;

// Wheel zoom (`pane_axis.rs`).

/// Wheel travel that doubles or halves what a time axis shows: one number for
/// the candles, the lane and every pane body, so a scroll means the same zoom
/// wherever the pointer rests.
pub(crate) const SCROLL_ZOOM_PX: f32 = 300.0;
