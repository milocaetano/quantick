//! A rolling window of frame durations: the mean, the rate and the worst.
//!
//! The app records one interval per frame and reads these back for its
//! health summary; the math reads no clock, so it lives below `ui-egui`.

use std::collections::VecDeque;
use std::time::Instant;

/// A rolling window of recent frame durations (milliseconds).
#[derive(Debug)]
pub struct FrameStats {
    samples: VecDeque<f32>,
    capacity: usize,
    /// When the last frame [`Self::record_frame`] saw began.
    last_frame: Option<Instant>,
}

impl FrameStats {
    /// A window holding the last `capacity` frame durations.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            last_frame: None,
        }
    }

    /// Record one frame's duration in milliseconds, evicting the oldest.
    pub fn record(&mut self, frame_ms: f32) {
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(frame_ms);
    }

    /// A frame begins `now`: record the interval since the previous one
    /// began. The first frame has no interval; a clock step back records zero.
    pub fn record_frame(&mut self, now: Instant) {
        if let Some(last) = self.last_frame.replace(now) {
            self.record(now.saturating_duration_since(last).as_secs_f32() * 1000.0);
        }
    }

    /// Nothing was shown since: the next interval is not a frame's.
    pub const fn pause(&mut self) {
        self.last_frame = None;
    }

    /// When the last frame [`Self::record_frame`] saw began.
    #[must_use]
    pub fn last_frame(&self) -> Option<Instant> {
        self.last_frame
    }

    /// Mean frame time over the window, or `None` if no frames yet.
    #[must_use]
    pub fn avg_ms(&self) -> Option<f32> {
        if self.samples.is_empty() {
            return None;
        }
        Some(self.samples.iter().sum::<f32>() / self.samples.len() as f32)
    }

    /// Rolling FPS derived from the mean frame time.
    #[must_use]
    pub fn fps(&self) -> Option<f32> {
        self.avg_ms()
            .map(|ms| if ms > 0.0 { 1000.0 / ms } else { f32::INFINITY })
    }

    /// Worst (longest) frame in the window.
    #[must_use]
    pub fn worst_ms(&self) -> Option<f32> {
        self.samples
            .iter()
            .copied()
            .fold(None, |acc, x| Some(acc.map_or(x, |a: f32| a.max(x))))
    }
}

/// The status bar's frame readout (`  60 fps ·  16.7 ms · cpu  4.2 ms`). A
/// figure with no frame measured yet reads `—`, never a zero no frame ran.
#[must_use]
pub fn perf_readout(fps: Option<f32>, frame_ms: Option<f32>, cpu_ms: Option<f32>) -> String {
    let figure = |value: Option<f32>, width: usize, decimals: usize| {
        value.map_or_else(
            || format!("{:>width$}", "—"),
            |value| format!("{value:>width$.decimals$}"),
        )
    };
    format!(
        "{} fps · {} ms · cpu {} ms",
        figure(fps, 4, 0),
        figure(frame_ms, 5, 1),
        figure(cpu_ms, 4, 1)
    )
}

#[cfg(test)]
#[path = "frame_stats_tests.rs"]
mod frame_stats_tests;
