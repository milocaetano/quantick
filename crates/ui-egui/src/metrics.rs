//! Performance metrics: frame times, FPS and feed lag.
//!
//! Tick charts update at high frequency, so the app must stay smooth under live
//! bursts. This module holds the pure, unit-tested metric math (rolling frame
//! stats, lag, threshold checks); the app owns the clocks and the tracing that
//! surfaces it. The engine is never involved — it stays log-free and
//! deterministic.

/// A frame slower than this (≈ 50 FPS) is flagged as a hitch.
pub const SLOW_FRAME_MS: f32 = 20.0;

// The tape's lag threshold lives with the tape cell it colours, in
// `quantick_feed::timing`, beside the staleness one.
pub use quantick_feed::timing::HIGH_LAG_MS;

// The rolling frame window is pure math, so it lives headless beside the
// input probe that paces a stress run; re-exported so callers keep its name.
pub use quantick_chart_interaction::frame_stats::FrameStats;

// Real time enters quantick at the feed host, the level that owns runtimes;
// re-exported so every caller here keeps one name, which a test may pin.
#[cfg(not(test))]
pub use quantick_feed::clock::wall_clock_ms;
/// The time a tab is told ([`quantick_session::tab_core::Now`]): `at`, and the wall clock read now.
pub fn now(at: std::time::Instant) -> quantick_session::tab_core::Now {
    quantick_session::tab_core::Now {
        at,
        wall_ms: wall_clock_ms(),
    }
}
#[cfg(test)]
/// The time a tab under test is built at: the pinned wall clock, if any.
pub fn test_now() -> quantick_session::tab_core::Now {
    now(std::time::Instant::now())
}
#[cfg(test)]
thread_local! {
    /// The wall clock this thread's last frame stood at, when its context was
    /// pinned (`app::tests::settled_frame`); `None` reads the real one.
    static PINNED_WALL_MS: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}
#[cfg(test)]
/// Under test, the wall clock a pinned frame set on this thread, else the real one.
pub fn wall_clock_ms() -> i64 {
    (PINNED_WALL_MS.with(std::cell::Cell::get)).unwrap_or_else(quantick_feed::clock::wall_clock_ms)
}
#[cfg(test)]
/// Set, or with `None` release, the wall clock [`wall_clock_ms`] reads on this thread.
pub(crate) fn pin_wall_clock(ms: Option<i64>) {
    PINNED_WALL_MS.with(|pinned| pinned.set(ms));
}
