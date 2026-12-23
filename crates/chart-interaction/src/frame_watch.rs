//! Which part of a frame held the window, when one did.
//!
//! The window marks the end of each stage; the next frame's start closes the
//! frame and answers a [`StalledFrame`] for one that took [`STALLED_FRAME`] or
//! more. Told every time, it reads no clock.

use std::time::{Duration, Instant};

/// A hand on the mouse notices a frame this long.
pub const STALLED_FRAME: Duration = Duration::from_millis(200);

/// At most one answer in this time: a slow stretch must not flood the log.
const BETWEEN_ANSWERS: Duration = Duration::from_secs(1);

/// The name of the time after the last stage: tessellation, paint, the buffer
/// swap and any wait past the repaint the window asked for.
pub const AFTER_STAGES: &str = "AfterStages";

/// A frame that held the window, from its start until the next was due and,
/// when that one came late, until it came.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StalledFrame {
    pub total: Duration,
    /// The longest part: a stage's name, or [`AFTER_STAGES`].
    pub slowest: &'static str,
    pub slowest_time: Duration,
    /// The window the longest part ran for; the root's for [`AFTER_STAGES`].
    pub window: u64,
    pub after_stages: Duration,
    /// Tessellation and paint after the stages, as the toolkit timed them.
    pub paint: Option<Duration>,
    /// What the window's thread ran until the next frame: far less than `total`
    /// means it waited, for a disk, a lock, the display or a busy machine.
    pub thread_cpu: Option<Duration>,
    /// Shorter stalls since the last answer, which this one stands for.
    pub swallowed: u32,
}

#[derive(Debug)]
struct OpenFrame {
    began: Instant,
    thread_cpu: Option<Duration>,
    marked: Instant,
    slowest: (&'static str, u64, Duration),
    /// A window painted. A hidden one's stages are timed too, but the wait
    /// for its next frame is nobody's.
    shown: bool,
}

/// What the window knows about its frames as one begins.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStart {
    /// The toolkit's time for the frame before: its stages and paint.
    pub measured: Option<Duration>,
    /// This thread's running total.
    pub thread_cpu: Option<Duration>,
}

/// The frame being timed, and the stall not yet answered.
#[derive(Debug)]
pub struct FrameWatch {
    /// How soon every shown frame asks for the next. Only a frame later than
    /// that is a stall: an idle window waits this long by its own wish.
    repaint: Duration,
    open: Option<OpenFrame>,
    held: Option<StalledFrame>,
    answered: Option<Instant>,
}

impl FrameWatch {
    #[must_use]
    pub const fn new(repaint: Duration) -> Self {
        Self {
            repaint,
            open: None,
            held: None,
            answered: None,
        }
    }

    /// Whether the frame under way was shown, so far.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.open.as_ref().is_some_and(|frame| frame.shown)
    }

    /// A frame begins `now`, which ends the one before.
    pub fn begin(&mut self, now: Instant, start: FrameStart) -> Option<StalledFrame> {
        let next = OpenFrame {
            began: now,
            thread_cpu: start.thread_cpu,
            marked: now,
            slowest: (AFTER_STAGES, 0, Duration::ZERO),
            shown: false,
        };
        if let Some(stall) = (self.open.replace(next))
            .map(|frame| frame.close(now, start, self.repaint))
            .filter(|frame| frame.total >= STALLED_FRAME)
        {
            self.hold(stall);
        }
        let waits = self
            .answered
            .is_some_and(|last| now.saturating_duration_since(last) < BETWEEN_ANSWERS);
        if waits || self.held.is_none() {
            return None;
        }
        self.answered = Some(now);
        self.held.take()
    }

    /// `stage` ended `now` in `window`: the time since the last mark is its.
    pub fn ended(&mut self, stage: &'static str, window: u64, now: Instant) {
        if let Some(frame) = &mut self.open {
            let took = now.saturating_duration_since(frame.marked);
            if took > frame.slowest.2 {
                frame.slowest = (stage, window, took);
            }
            frame.marked = now;
        }
    }

    /// The stages of `window` begin `now`: this frame is shown.
    pub fn window_began(&mut self, window: u64, now: Instant) {
        self.ended("BetweenWindows", window, now);
        if let Some(frame) = &mut self.open {
            frame.shown = true;
        }
    }

    fn hold(&mut self, stall: StalledFrame) {
        let swallowed = self.held.map_or(0, |held| held.swallowed + 1);
        let worst = self
            .held
            .filter(|held| held.total > stall.total)
            .unwrap_or(stall);
        self.held = Some(StalledFrame { swallowed, ..worst });
    }
}

impl OpenFrame {
    fn close(self, now: Instant, start: FrameStart, repaint: Duration) -> StalledFrame {
        let stages = self.marked.saturating_duration_since(self.began);
        let paint =
            (start.measured.filter(|_| self.shown)).map(|measured| measured.saturating_sub(stages));
        let late = (now.saturating_duration_since(self.marked)).saturating_sub(repaint);
        let after_stages = if self.shown {
            late.max(paint.unwrap_or_default())
        } else {
            Duration::ZERO
        };
        let (slowest, window, slowest_time) = if after_stages > self.slowest.2 {
            (AFTER_STAGES, 0, after_stages)
        } else {
            self.slowest
        };
        StalledFrame {
            total: stages + after_stages,
            slowest,
            slowest_time,
            window,
            after_stages,
            paint,
            thread_cpu: (start.thread_cpu)
                .zip(self.thread_cpu)
                .map(|(end, start)| end.saturating_sub(start)),
            swallowed: 0,
        }
    }
}

#[cfg(test)]
#[path = "frame_watch_tests.rs"]
mod frame_watch_tests;
