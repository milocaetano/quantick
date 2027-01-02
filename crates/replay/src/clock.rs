//! The playback clock: how much of a recorded session has been reached.
//!
//! Deterministic and clock-free: [`Playhead::advance`] is told how much real
//! time passed and never reads one, so the same deltas always emit the same
//! trades in the same batches. The playhead owns no trades; callers pass the
//! session's slice into each method, which keeps it `Copy` and lifetime-free.

use crate::recording::{RecordAsk, RecordStatus};
use quantick_engine::Trade;

/// The speeds the transport offers, in market-seconds per real second.
pub const SPEEDS: [f32; 7] = [1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 50.0];

/// What the UI, or a control call, asks the transport to do. The feed's
/// replay worker carries it out on its [`Playhead`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReplayControl {
    /// Start playing (restarting first if the session already finished).
    Play,
    /// Stop advancing, keeping the position.
    Pause,
    /// Play if paused, pause if playing.
    TogglePlay,
    /// Change the speed multiplier; the position does not move.
    SetSpeed(f32),
    /// Jump to a fraction of the session, `0.0`..=`1.0`.
    SeekToFraction(f32),
    /// Jump back to the first print.
    Restart,
}

/// One tab's replay transport, as its bar and `replay.transport.set` send to
/// it. The feed's port implements it over the worker's command queue.
pub trait ReplayTransport {
    /// The tab plays a recording, so a transport is there to drive.
    fn is_replaying(&self) -> bool;
    /// Queue `control` for the replay worker; `false` when the queue did not
    /// take it.
    fn send_control(&mut self, control: ReplayControl) -> bool;
    /// Start, stop or report the recording of what this tab's feed delivers;
    /// `None` from a transport that cannot record.
    fn record(&mut self, _ask: RecordAsk) -> Option<RecordStatus> {
        None
    }
}

/// Where a playing recording stands, as one reading of the worker's playhead.
///
/// A plain value the feed host reads once a tick and tells the tab, so the
/// tab never holds the worker's shared state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Playback {
    /// Market time reached, in epoch milliseconds.
    pub position_ms: i64,
    /// Timestamp of the session's first print.
    pub start_ms: i64,
    /// Timestamp of the session's last print.
    pub end_ms: i64,
    /// How many prints have been released.
    pub played: usize,
    /// How many prints the session holds.
    pub total: usize,
    /// The speed multiplier.
    pub speed: f32,
    /// Whether playback is running.
    pub playing: bool,
    /// Whether the session has played out.
    pub finished: bool,
    /// Restarts and seeks applied so far; changes when the playhead jumped.
    pub rewinds: u64,
    /// Where the last restart or seek landed, in epoch milliseconds.
    pub rewind_target_ms: i64,
}

impl Playback {
    /// Logical replay time: milliseconds of session time since the first
    /// trade, in the recording's own clock. This is the control trace's time
    /// axis (contract §11); wall-clock time never enters it.
    #[must_use]
    pub fn elapsed_ms(&self) -> i64 {
        self.position_ms.saturating_sub(self.start_ms)
    }

    /// Where the last restart or seek landed, as session-elapsed
    /// milliseconds — the position the rerun started from.
    #[must_use]
    pub fn rewind_target_elapsed_ms(&self) -> i64 {
        self.rewind_target_ms.saturating_sub(self.start_ms)
    }

    /// How far through the session playback is, `0.0`..=`1.0`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        let span = self.end_ms.saturating_sub(self.start_ms);
        if span <= 0 {
            return if self.finished { 1.0 } else { 0.0 };
        }
        let elapsed = self.position_ms.saturating_sub(self.start_ms) as f64;
        (elapsed / span as f64).clamp(0.0, 1.0) as f32
    }
}

/// Slowest and fastest speed the clock accepts, so a stray value cannot stall
/// playback or run a session out in one frame.
pub const MIN_SPEED: f32 = 0.1;
pub const MAX_SPEED: f32 = 1000.0;

/// Market time that may pass with no prints before the clock jumps ahead over
/// the hole (lunch lull, halt, overnight). Two seconds keeps live rhythm.
pub const DEFAULT_SKIP_IDLE_MS: i64 = 2_000;

/// Most trades one [`Playhead::advance`] hands back. A cap, not a filter: the
/// rest come on the next call and the clock stays with them. Sized well above a
/// real B3 burst at 50×, so it only engages on pathological data.
pub const DEFAULT_MAX_BATCH: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackConfig {
    /// Market seconds per real second.
    pub speed: f32,
    /// Jump forward when the next print is further away than this. `None` plays
    /// every idle gap in full.
    pub skip_idle_over_ms: Option<i64>,
    pub max_batch: usize,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            speed: 1.0,
            skip_idle_over_ms: Some(DEFAULT_SKIP_IDLE_MS),
            max_batch: DEFAULT_MAX_BATCH,
        }
    }
}

/// A range of trades to emit, as indices into the session's trade slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batch {
    /// First trade index, inclusive.
    pub start: usize,
    /// Last trade index, exclusive.
    pub end: usize,
    /// Whether the clock jumped over an idle gap to reach this batch.
    pub skipped_gap: bool,
}

impl Batch {
    #[must_use]
    pub fn empty(at: usize) -> Self {
        Self {
            start: at,
            end: at,
            skipped_gap: false,
        }
    }

    #[must_use]
    pub fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }

    #[must_use]
    pub fn range(self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}

/// Where playback has reached in a session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playhead {
    position_ms: i64,
    /// Market time owed but under a whole millisecond, carried to the next advance.
    carry_ms: f64,
    start_ms: i64,
    end_ms: i64,
    cursor: usize,
    first: usize,
    total: usize,
    playing: bool,
    config: PlaybackConfig,
}

/// The instant a fraction of the session stands for, `0.0` being the open and
/// `1.0` the close: where a seek lands, and what a drag previews before it.
#[must_use]
pub fn position_at_fraction(start_ms: i64, end_ms: i64, fraction: f32) -> i64 {
    let span = end_ms.saturating_sub(start_ms) as f64;
    let offset = (span * f64::from(fraction.clamp(0.0, 1.0))).round() as i64;
    start_ms.saturating_add(offset)
}

impl Playhead {
    /// A playhead parked on the first trade of `trades`, paused. An empty session
    /// yields a playhead that is immediately finished.
    #[must_use]
    pub fn new(trades: &[Trade], config: PlaybackConfig) -> Self {
        Self::opening_at(trades, config, 0)
    }

    /// A playhead whose session opens at `first`, paused on that print.
    ///
    /// Prints before `first` are a joined day the caller already charted as
    /// history: [`Playhead::restart`] returns to `first`, a seek stays at or after
    /// it, and [`Playhead::progress`] measures the session only. They stay in the
    /// slice so indices and timestamps mean the same to every caller. `first` past
    /// the end parks a finished playhead.
    #[must_use]
    pub fn opening_at(trades: &[Trade], config: PlaybackConfig, first: usize) -> Self {
        let first = first.min(trades.len());
        // Past the end there is no session print; the joined day's last print
        // is the only honest reading left.
        let start_ms = trades
            .get(first)
            .or_else(|| trades.last())
            .map_or(0, |t| t.timestamp_ms);
        Self {
            position_ms: start_ms,
            carry_ms: 0.0,
            start_ms,
            end_ms: trades.last().map_or(0, |t| t.timestamp_ms),
            cursor: first,
            first,
            total: trades.len(),
            playing: false,
            config: PlaybackConfig {
                speed: config.speed.clamp(MIN_SPEED, MAX_SPEED),
                // A cap of zero would return empty batches forever and stall
                // playback silently; one print per advance always finishes.
                max_batch: config.max_batch.max(1),
                ..config
            },
        }
    }

    /// Advance by `wall_delta_ms` of real time and return the trades that fall
    /// due, as indices into the same slice the playhead was built from.
    ///
    /// Returns an empty batch when paused, finished, or when no print is due
    /// yet. Negative or non-finite deltas are treated as zero: a clock that
    /// jumps backwards must never rewind the market.
    pub fn advance(&mut self, trades: &[Trade], wall_delta_ms: f64) -> Batch {
        if !self.playing || self.is_finished() {
            return Batch::empty(self.cursor);
        }
        if wall_delta_ms.is_finite() && wall_delta_ms > 0.0 {
            self.carry_ms += wall_delta_ms * f64::from(self.config.speed);
        }
        let delta = self.carry_ms.floor();
        self.carry_ms -= delta;
        let mut target = self.position_ms.saturating_add(delta as i64);

        let mut skipped_gap = false;
        if let Some(limit) = self.config.skip_idle_over_ms
            && let Some(next) = trades.get(self.cursor)
            && next.timestamp_ms.saturating_sub(target) > limit
        {
            target = next.timestamp_ms;
            skipped_gap = true;
            self.carry_ms = 0.0;
        }

        let due = self.cursor + trades[self.cursor..].partition_point(|t| t.timestamp_ms <= target);
        let end = due.min(self.cursor.saturating_add(self.config.max_batch));

        if end < due {
            // Capped: stay with the undelivered prints instead of stepping
            // over them. The clock falls behind, honestly.
            self.position_ms = trades[end.saturating_sub(1)].timestamp_ms;
            self.carry_ms = 0.0;
        } else {
            self.position_ms = target.min(self.end_ms);
        }

        let batch = Batch {
            start: self.cursor,
            end,
            skipped_gap,
        };
        self.cursor = end;
        batch
    }

    /// Move to `target_ms` of market time, returning the trades between the old
    /// and new position when seeking forward.
    ///
    /// Seeking backwards returns an empty batch: the caller has to rebuild its
    /// chart from the new cursor, because bars that were already closed cannot
    /// be un-closed. [`Playhead::cursor`] is where to restart from.
    pub fn seek_to(&mut self, trades: &[Trade], target_ms: i64) -> Batch {
        let target = target_ms.clamp(self.start_ms, self.end_ms);
        let index = trades.partition_point(|t| t.timestamp_ms <= target);
        let batch = if index >= self.cursor {
            Batch {
                start: self.cursor,
                end: index,
                skipped_gap: true,
            }
        } else {
            Batch::empty(index)
        };
        self.position_ms = target;
        self.carry_ms = 0.0;
        self.cursor = index;
        batch
    }

    /// Seek to a fraction of the session, `0.0` being the open and `1.0` the
    /// close. See [`Playhead::seek_to`] for the backwards case.
    pub fn seek_to_fraction(&mut self, trades: &[Trade], fraction: f32) -> Batch {
        self.seek_to(
            trades,
            position_at_fraction(self.start_ms, self.end_ms, fraction),
        )
    }

    /// Park back on the session's first trade (never into a joined day), keeping
    /// speed and play state.
    pub fn restart(&mut self) {
        self.position_ms = self.start_ms;
        self.carry_ms = 0.0;
        self.cursor = self.first;
    }

    /// Start playing. A finished session restarts from the open.
    pub fn play(&mut self) {
        if self.is_finished() {
            self.restart();
        }
        self.playing = true;
    }

    /// Stop advancing; the position is kept.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn toggle(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Change the speed, clamped to [`MIN_SPEED`]..=[`MAX_SPEED`]. The position
    /// is untouched, so speed can be changed mid-playback without a jump.
    pub fn set_speed(&mut self, speed: f32) {
        self.config.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
    }

    #[must_use]
    pub fn speed(&self) -> f32 {
        self.config.speed
    }

    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.cursor >= self.total
    }

    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Market time reached, in epoch milliseconds.
    #[must_use]
    pub fn position_ms(&self) -> i64 {
        self.position_ms
    }

    #[must_use]
    pub fn start_ms(&self) -> i64 {
        self.start_ms
    }

    #[must_use]
    pub fn end_ms(&self) -> i64 {
        self.end_ms
    }

    /// How far through the session playback is, `0.0`..=`1.0`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        let span = self.end_ms.saturating_sub(self.start_ms);
        if span <= 0 {
            return if self.is_finished() { 1.0 } else { 0.0 };
        }
        let elapsed = self.position_ms.saturating_sub(self.start_ms) as f64;
        (elapsed / span as f64).clamp(0.0, 1.0) as f32
    }

    /// How many trades the session holds, the joined day included.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// Index of the session's own first trade: how many prints in front of it
    /// came from a joined day, and `0` when none did.
    #[must_use]
    pub fn first(&self) -> usize {
        self.first
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod clock_tests;
