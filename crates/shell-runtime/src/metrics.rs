//! Performance metrics: frame times, FPS and feed lag.
//!
//! Tick charts update at high frequency, so the app must stay smooth under live
//! bursts. This module holds the frame threshold and the wall clock the shell
//! reads; the rolling frame window is `quantick_chart_interaction::frame_stats`
//! and the tape's lag threshold is `quantick_feed::timing`. The engine is never
//! involved — it stays log-free and deterministic.

/// A frame slower than this (≈ 50 FPS) is flagged as a hitch.
pub const SLOW_FRAME_MS: f32 = 20.0;

/// The wall clock, in Unix milliseconds. Real time enters quantick at the
/// feed host, the level that owns runtimes; every shell caller reads it here,
/// so a test build can pin it in one place.
#[cfg(not(any(test, feature = "test-support")))]
#[must_use]
pub fn wall_clock_ms() -> i64 {
    quantick_feed::clock::wall_clock_ms()
}

/// The time a tab is told ([`quantick_session::tab_core::Now`]): `at`, and the wall clock read now.
#[must_use]
pub fn now(at: std::time::Instant) -> quantick_session::tab_core::Now {
    quantick_session::tab_core::Now {
        at,
        wall_ms: wall_clock_ms(),
    }
}

/// The time a tab under test is built at: the pinned wall clock, if any.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn test_now() -> quantick_session::tab_core::Now {
    now(std::time::Instant::now())
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The wall clock this thread's last frame stood at, when its context was
    /// pinned (the shell's settled-frame test helper); `None` reads the real one.
    static PINNED_WALL_MS: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Under test, the wall clock a pinned frame set on this thread, else the real one.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn wall_clock_ms() -> i64 {
    (PINNED_WALL_MS.with(std::cell::Cell::get)).unwrap_or_else(quantick_feed::clock::wall_clock_ms)
}

/// Set, or with `None` release, the wall clock [`wall_clock_ms`] reads on this thread.
#[cfg(any(test, feature = "test-support"))]
pub fn pin_wall_clock(ms: Option<i64>) {
    PINNED_WALL_MS.with(|pinned| pinned.set(ms));
}

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod metrics_tests;
