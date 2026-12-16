//! The clock a Cedro book diff is stamped on: the tape's own.
//!
//! Cedro's prints carry B3's exchange time; its book lines carry none, so a
//! diff stamped with the local clock lands on another axis. The two drift
//! apart by the feed's lag and the PC clock's skew (measured on a 2026-12-11
//! WINZ26 capture: arrival minus exchange from -31 to +65 ms in continuous
//! trading, 238 ms in a burst), and on a tick-slot axis a fast move turns
//! that into bars of gap: the aggression bubbles left beside the spread they
//! traded against. Contract: a diff is stamped with the newest live print's
//! exchange time carried forward by the local time elapsed since that print
//! was routed — inferred, never read off the wire — and before a symbol's
//! first print with its arrival time. Stamps never rewind per symbol. The
//! MetaTrader bridge stamps its book by the same rule (`BookStampMs`).

use std::time::Instant;

/// One symbol's book clock. Owned by the bridge, keyed by symbol.
#[derive(Debug, Default)]
pub struct BookClock {
    /// Newest live print's exchange time and the instant it was routed.
    anchor: Option<(i64, Instant)>,
    last_stamp: Option<i64>,
}

impl BookClock {
    /// A live print routed at `at`. Only a newer exchange time moves the
    /// anchor: prints sharing a millisecond keep the first one's instant, and
    /// a late or resent older print never pulls the clock back.
    pub fn note_print(&mut self, exchange_ms: i64, at: Instant) {
        if self
            .anchor
            .is_none_or(|(anchored, _)| exchange_ms > anchored)
        {
            self.anchor = Some((exchange_ms, at));
        }
    }

    /// The stamp for a book change seen at `at`; `arrival_ms` is the local
    /// wall clock at that instant, used only before the first print.
    pub fn stamp(&mut self, at: Instant, arrival_ms: i64) -> i64 {
        let carried = match self.anchor {
            Some((exchange_ms, anchored_at)) => {
                let elapsed = at.saturating_duration_since(anchored_at).as_millis();
                exchange_ms.saturating_add(i64::try_from(elapsed).unwrap_or(i64::MAX))
            }
            None => arrival_ms,
        };
        let stamp = self.last_stamp.map_or(carried, |last| last.max(carried));
        self.last_stamp = Some(stamp);
        stamp
    }
}

#[cfg(test)]
#[path = "book_clock_tests.rs"]
mod book_clock_tests;
