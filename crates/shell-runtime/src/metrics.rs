//! Performance metrics: frame times, FPS and feed lag.
//!
//! Tick charts update at high frequency, so the app must stay smooth under live
//! bursts. This module holds the frame threshold and the clocks the shell
//! reads; the rolling frame window is `quantick_chart_interaction::frame_stats`
//! and the tape's lag threshold is `quantick_feed::timing`. The engine is never
//! involved — it stays log-free and deterministic.

use quantick_orderflow::frame_stages::{FrameLaps, FrameStage, StageMarks};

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

/// The monotonic clock, read now: every `Instant` the window holds starts
/// here. The window reads it once at the top of each frame and hands that
/// `now` down; a caller no frame time reaches — a port callback whose
/// signature carries none, a constructor, a deadline or budget measured
/// mid-frame — reads it here rather than in `ui-egui`.
#[must_use]
pub fn instant_now() -> std::time::Instant {
    std::time::Instant::now()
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

/// The stopwatch an order-flow pane's frame stages are timed on: each mark
/// ([`StageMarks::ended`]) laps the time since the previous one, or since
/// [`StageClock::start`], under the stage that ended. The pane takes the laps
/// (`OrderflowPane::record_stages`).
#[derive(Debug)]
pub struct StageClock {
    last: std::time::Instant,
    laps: FrameLaps,
}

impl StageClock {
    #[must_use]
    pub fn start() -> Self {
        Self {
            last: instant_now(),
            laps: FrameLaps::default(),
        }
    }

    #[must_use]
    pub fn laps(&self) -> &FrameLaps {
        &self.laps
    }
}

impl StageMarks for StageClock {
    fn ended(&mut self, stage: FrameStage, primitives: Option<usize>) {
        let now = instant_now();
        let elapsed = now.saturating_duration_since(self.last);
        self.laps.add(stage, elapsed, primitives);
        self.last = now;
    }
}

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod metrics_tests;
