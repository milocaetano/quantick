//! One subscriber's event channel, and the prints that found it full: marked
//! as a gap, not lost without a word.
//!
//! Contract: once a tape event does not fit, every one after it waits behind
//! the gap: nothing newer is delivered until a
//! [`FeedEvent::Continuity`] covering what was lost has gone out. The hub
//! calls [`TapeOut::mark_gap`] on its timer, so the mark does not wait for
//! the next print. A session that ends takes a gap still owed with it.

use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};
use tokio::sync::mpsc::{self, error::TrySendError};
use tracing::warn;

/// At this many gaps owed, the last one takes in what is lost next.
const MOST_OWED: usize = 64;

struct Owed {
    gap: FeedGap,
    /// Prints lost here; else a gap the source told, with bounds of its own.
    prints: bool,
}

pub(crate) struct TapeOut {
    events_tx: mpsc::Sender<FeedEvent>,
    /// The newest print or gap end delivered or owed.
    covered_ms: Option<i64>,
    /// What was lost, not told yet, in order.
    owed: Vec<Owed>,
}

/// The stretch of market time a tape event covers, and whether by prints;
/// `None` for one that carries no print.
fn span(event: &FeedEvent) -> Option<Owed> {
    let trades = match event {
        FeedEvent::Live(trade) => std::slice::from_ref(trade),
        FeedEvent::LiveBatch(trades)
        | FeedEvent::Backfilled(trades)
        | FeedEvent::Refilled(trades) => trades,
        FeedEvent::Continuity(continuity) => {
            let prints = false;
            return continuity.gap.map(|gap| Owed { gap, prints });
        }
        _ => return None,
    };
    let gap = FeedGap {
        from_ms: trades.first()?.timestamp_ms,
        to_ms: trades.last()?.timestamp_ms,
    };
    Some(Owed { gap, prints: true })
}

impl TapeOut {
    pub(crate) fn new(events_tx: mpsc::Sender<FeedEvent>) -> Self {
        Self {
            events_tx,
            covered_ms: None,
            owed: Vec::new(),
        }
    }

    /// Deliver what is not tape, past any gap owed; dropped when full.
    pub(crate) fn pass(&self, event: FeedEvent) {
        let _ = self.events_tx.try_send(event);
    }

    /// Deliver `event`, or remember the stretch it covers as lost.
    pub(crate) fn send(&mut self, symbol: &str, event: FeedEvent) {
        let span = span(&event);
        let sent = self.mark_gap()
            && !matches!(self.events_tx.try_send(event), Err(TrySendError::Full(_)));
        let Some(Owed { mut gap, prints }) = span else {
            return;
        };
        let covered = self.covered_ms.unwrap_or(gap.from_ms);
        self.covered_ms = Some(covered.max(gap.to_ms));
        if sent {
            return;
        }
        if prints {
            // From the last print heard, so the seam has two sides and prints
            // sent a second time are not lost ones.
            gap = FeedGap {
                from_ms: covered.min(gap.to_ms),
                to_ms: covered.max(gap.to_ms),
            };
        }
        if self.owed.is_empty() {
            warn!(
                symbol,
                "subscriber's channel full; the prints lost are marked as a gap"
            );
        }
        let full = self.owed.len() >= MOST_OWED;
        match self.owed.last_mut() {
            Some(last) if full || (last.prints && prints) => {
                last.gap.from_ms = last.gap.from_ms.min(gap.from_ms);
                last.gap.to_ms = last.gap.to_ms.max(gap.to_ms);
            }
            _ => self.owed.push(Owed { gap, prints }),
        }
    }

    /// Tell the gaps owed; `false` while one still finds no room.
    pub(crate) fn mark_gap(&mut self) -> bool {
        let events_tx = &self.events_tx;
        let told = self.owed.iter().take_while(|owed| {
            let gap = FeedEvent::Continuity(FeedContinuity::unrecorded(owed.gap));
            !matches!(events_tx.try_send(gap), Err(TrySendError::Full(_)))
        });
        let told = told.count();
        self.owed.drain(..told);
        self.owed.is_empty()
    }
}

#[cfg(test)]
#[path = "tape_out_tests.rs"]
mod tape_out_tests;
