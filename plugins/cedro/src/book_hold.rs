//! When a held, crossed book stops being a passing lock and becomes a stale image.
//!
//! The `BQT` book is kept by queue position, and a crossed or locked book
//! publishes nothing. A trade locks it for a few lines (the new bid lands
//! before the consumed ask leaves) and a B3 auction crosses it for minutes;
//! but one mis-tracked line leaves a ghost order that crosses it for good, and
//! the host then shows a frozen book with nothing to say so. [`CrossHold`]
//! bounds the hold: outside an auction, a cross that outlives
//! [`CROSSED_HOLD_LIMIT`] asks for a fresh snapshot, never more often than a
//! backoff that doubles while resyncs fail to cure it.

use std::time::{Duration, Instant};

/// How long a book may stay crossed outside an auction before its image is
/// treated as stale. A lock between two lines of one trade lasts milliseconds.
pub const CROSSED_HOLD_LIMIT: Duration = Duration::from_secs(3);

/// The shortest gap between two resyncs of one book; doubles with each resync
/// that does not leave a healthy book behind it, up to [`RESYNC_BACKOFF_MAX`].
pub const RESYNC_BACKOFF_FIRST: Duration = Duration::from_secs(10);

/// The longest gap between two resyncs of one book.
pub const RESYNC_BACKOFF_MAX: Duration = Duration::from_secs(300);

/// Why a book is rebuilt from a fresh snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResyncReason {
    /// Crossed this long outside an auction.
    LastingCross { held: Duration },
    /// A book line could not be read, so later positions are unreliable.
    Unreadable,
}

/// What one look at a book's condition decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldStep {
    Steady,
    /// The book just crossed: its output is held from now.
    Entered,
    /// The book uncrossed after being held this long.
    Left {
        held: Duration,
    },
    /// Drop the book and subscribe it again.
    Resync(ResyncReason),
}

/// The book's condition at one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BookCondition {
    pub crossed: bool,
    /// A line was lost since the last snapshot.
    pub unreadable: bool,
    /// The quote says the instrument is in an auction, where a crossed book
    /// is real.
    pub auction: bool,
}

/// Per-symbol crossed-hold bookkeeping. Pure: the caller states the time.
#[derive(Debug, Clone, Default)]
pub struct CrossHold {
    since: Option<Instant>,
    /// A trade printed during the hold: B3 auctions trade only as they end,
    /// so the quote's auction phase no longer excuses the cross.
    traded_while_held: bool,
    /// Resyncs since the book was last healthy past the backoff.
    resyncs: u32,
    next_resync_at: Option<Instant>,
}

impl CrossHold {
    /// A trade printed for the symbol.
    pub fn note_trade(&mut self) {
        if self.since.is_some() {
            self.traded_while_held = true;
        }
    }

    pub fn observe(&mut self, book: BookCondition, now: Instant) -> HoldStep {
        if book.unreadable && self.may_resync(now) {
            self.since = None;
            return self.resync(now, ResyncReason::Unreadable);
        }
        match (book.crossed, self.since) {
            (false, since) => {
                self.since = None;
                self.traded_while_held = false;
                if !book.unreadable && self.next_resync_at.is_none_or(|at| now >= at) {
                    self.resyncs = 0;
                    self.next_resync_at = None;
                }
                since.map_or(HoldStep::Steady, |since| HoldStep::Left {
                    held: now.saturating_duration_since(since),
                })
            }
            (true, None) => {
                self.since = Some(now);
                self.traded_while_held = false;
                HoldStep::Entered
            }
            (true, Some(since)) => {
                let held = now.saturating_duration_since(since);
                let auction = book.auction && !self.traded_while_held;
                if held >= CROSSED_HOLD_LIMIT && !auction && self.may_resync(now) {
                    self.since = None;
                    self.traded_while_held = false;
                    self.resync(now, ResyncReason::LastingCross { held })
                } else {
                    HoldStep::Steady
                }
            }
        }
    }

    fn may_resync(&self, now: Instant) -> bool {
        self.next_resync_at.is_none_or(|at| now >= at)
    }

    fn resync(&mut self, now: Instant, reason: ResyncReason) -> HoldStep {
        let backoff = RESYNC_BACKOFF_FIRST
            .saturating_mul(1 << self.resyncs.min(8))
            .min(RESYNC_BACKOFF_MAX);
        self.resyncs = self.resyncs.saturating_add(1);
        self.next_resync_at = Some(now + backoff);
        HoldStep::Resync(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crossed() -> BookCondition {
        BookCondition {
            crossed: true,
            ..BookCondition::default()
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_passing_lock_is_held_and_released() {
        let t0 = Instant::now();
        let mut hold = CrossHold::default();
        assert_eq!(hold.observe(crossed(), t0), HoldStep::Entered);
        assert_eq!(hold.observe(crossed(), t0 + ms(16)), HoldStep::Steady);
        assert_eq!(
            hold.observe(BookCondition::default(), t0 + ms(32)),
            HoldStep::Left { held: ms(32) }
        );
        assert_eq!(
            hold.observe(BookCondition::default(), t0 + ms(48)),
            HoldStep::Steady
        );
    }

    #[test]
    fn a_lasting_cross_outside_an_auction_asks_for_a_resync() {
        let t0 = Instant::now();
        let mut hold = CrossHold::default();
        hold.observe(crossed(), t0);
        assert_eq!(
            hold.observe(crossed(), t0 + CROSSED_HOLD_LIMIT - ms(1)),
            HoldStep::Steady
        );
        assert_eq!(
            hold.observe(crossed(), t0 + CROSSED_HOLD_LIMIT),
            HoldStep::Resync(ResyncReason::LastingCross {
                held: CROSSED_HOLD_LIMIT
            })
        );
    }

    #[test]
    fn an_auction_holds_the_cross_until_a_trade_prints() {
        let t0 = Instant::now();
        let auction = BookCondition {
            crossed: true,
            auction: true,
            ..BookCondition::default()
        };
        let mut hold = CrossHold::default();
        hold.observe(auction, t0);
        let late = t0 + Duration::from_secs(600);
        assert_eq!(hold.observe(auction, late), HoldStep::Steady);

        // Trades print while the quote still reads "auction": the phase is
        // stale, the cross is not an auction.
        hold.note_trade();
        assert!(matches!(
            hold.observe(auction, late + ms(1)),
            HoldStep::Resync(ResyncReason::LastingCross { .. })
        ));
    }

    #[test]
    fn resyncs_that_do_not_cure_the_cross_back_off() {
        let t0 = Instant::now();
        let mut hold = CrossHold::default();
        let mut now = t0;
        let mut resync_at = Vec::new();
        while now < t0 + Duration::from_secs(120) {
            if let HoldStep::Resync(_) = hold.observe(crossed(), now) {
                resync_at.push(now.duration_since(t0).as_secs());
            }
            now += ms(500);
        }
        assert_eq!(resync_at, vec![3, 13, 33, 73]);
    }

    #[test]
    fn a_book_healthy_past_the_backoff_resyncs_promptly_again() {
        let t0 = Instant::now();
        let mut hold = CrossHold::default();
        hold.observe(crossed(), t0);
        assert!(matches!(
            hold.observe(crossed(), t0 + CROSSED_HOLD_LIMIT),
            HoldStep::Resync(_)
        ));
        let healthy = t0 + Duration::from_secs(60);
        hold.observe(BookCondition::default(), healthy);
        hold.observe(crossed(), healthy + ms(1));
        assert!(matches!(
            hold.observe(crossed(), healthy + ms(1) + CROSSED_HOLD_LIMIT),
            HoldStep::Resync(_)
        ));
    }

    #[test]
    fn an_unreadable_line_resyncs_at_once_within_the_backoff() {
        let t0 = Instant::now();
        let mut hold = CrossHold::default();
        let lost = BookCondition {
            unreadable: true,
            ..BookCondition::default()
        };
        assert_eq!(
            hold.observe(lost, t0),
            HoldStep::Resync(ResyncReason::Unreadable)
        );
        assert_eq!(hold.observe(lost, t0 + ms(16)), HoldStep::Steady);
        assert_eq!(
            hold.observe(lost, t0 + RESYNC_BACKOFF_FIRST),
            HoldStep::Resync(ResyncReason::Unreadable)
        );
    }
}
