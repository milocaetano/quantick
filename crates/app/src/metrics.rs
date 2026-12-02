//! Performance metrics: frame times, FPS and feed lag.
//!
//! Tick charts update at high frequency, so the app must stay smooth under live
//! bursts. This module holds the pure, unit-tested metric math (rolling frame
//! stats, lag, threshold checks); the app owns the clocks and the tracing that
//! surfaces it. The engine is never involved — it stays log-free and
//! deterministic.

/// A frame slower than this (≈ 50 FPS) is flagged as a hitch.
pub const SLOW_FRAME_MS: f32 = 20.0;

// The tape's lag and staleness thresholds live with the tape cell they
// colour, in `quantick_feed::timing`.
pub use quantick_feed::timing::{HIGH_LAG_MS, STALE_TAPE_MS};

// The rolling frame window is pure math, so it lives headless beside the
// input probe that paces a stress run; re-exported so callers keep its name.
pub use quantick_chart_interaction::frame_stats::FrameStats;

// Lives with the feed host, the level of the graph that owns runtimes and so
// the level where real time enters quantick; re-exported so every caller here
// keeps one name for it. Nothing below that crate reads a clock at all.
pub use quantick_feed::clock::wall_clock_ms;
