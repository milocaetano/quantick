//! When a tab presses Reconnect by itself after its data plugin died.
//!
//! A login can stand behind a plugin, so every rule errs toward not trying.
//! The press is the one a user makes: it recovers or marks what was missed.
//! Data sessions only; an order session is never started from here.

/// The wait before each automatic try.
const DELAYS_MS: [i64; 5] = [1_000, 2_000, 5_000, 15_000, 30_000];
/// Tries in a row that may bring no live data.
const SILENT_TRIES: u8 = 2;
/// A session that delivered and lived this long starts the delays over; a
/// shorter one walks on, so a plugin that keeps crashing is left alone.
const STEADY_MS: i64 = 60_000;

/// What to do about a session that ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    /// A try was just put down: say the chart is reconnecting.
    Scheduled,
    Press,
    GaveUp,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Retry {
    live_at_attach: u64,
    said_attention: bool,
    delivered_before: bool,
    silent: u8,
    tried: usize,
    /// Set once this session's end was judged; holds when to press.
    judged: Option<Option<i64>>,
}

impl Retry {
    /// A new session, with `live_trades` printed before it.
    pub(crate) fn attach(&mut self, live_trades: u64) {
        self.live_at_attach = live_trades;
        self.said_attention = false;
        self.judged = None;
    }

    /// Whether the plugin last asked for the user's `attention`.
    pub(crate) fn said(&mut self, attention: bool) {
        self.said_attention = attention;
    }

    /// Another market's timeline: what ran before proves nothing about it.
    pub(crate) fn forget(&mut self) {
        self.delivered_before = false;
        self.silent = 0;
        self.tried = 0;
    }

    /// The step at `now_ms` for an ended session that lived `lived_ms`.
    pub(crate) fn step(&mut self, now_ms: i64, live_trades: u64, lived_ms: i64) -> Step {
        if self.said_attention {
            self.judged = Some(None);
            return Step::Nothing;
        }
        match self.judged {
            Some(Some(due)) if now_ms >= due => {
                self.judged = Some(None);
                Step::Press
            }
            Some(_) => Step::Nothing,
            None => {
                self.judged = Some(None);
                if live_trades > self.live_at_attach {
                    self.delivered_before = true;
                    self.silent = 0;
                    if lived_ms >= STEADY_MS {
                        self.tried = 0;
                    }
                }
                if !self.delivered_before {
                    return Step::Nothing;
                }
                match DELAYS_MS.get(self.tried) {
                    Some(delay) if self.silent < SILENT_TRIES => {
                        self.judged = Some(Some(now_ms.saturating_add(*delay)));
                        self.tried += 1;
                        self.silent += 1;
                        Step::Scheduled
                    }
                    _ => Step::GaveUp,
                }
            }
        }
    }
}
