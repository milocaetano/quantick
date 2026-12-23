//! One subscriber's end of the tape: prints that found its channel full are
//! marked as a gap, never lost without a word.
//!
//! Contract: once a tape event does not fit, every one after it waits behind
//! the gap: nothing newer is delivered until a
//! [`FeedEvent::Continuity`] covering what was lost has gone out. The hub
//! calls [`TapeOut::mark_gap`] on its timer, so the mark does not wait for
//! the next print.

use quantick_engine::Trade;
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};
use tokio::sync::mpsc::{self, error::TrySendError};
use tracing::warn;

pub(crate) struct TapeOut {
    events_tx: mpsc::Sender<FeedEvent>,
    /// The newest print or gap end delivered.
    heard_ms: Option<i64>,
    /// What was lost since, not told yet.
    lost: Option<FeedGap>,
}

/// The stretch of market time a tape event covers; `None` for one that
/// carries no print.
fn span(event: &FeedEvent) -> Option<FeedGap> {
    let of = |trades: &[Trade]| {
        let (first, last) = (trades.first()?, trades.last()?);
        Some(FeedGap {
            from_ms: first.timestamp_ms,
            to_ms: last.timestamp_ms,
        })
    };
    match event {
        FeedEvent::Live(trade) => of(std::slice::from_ref(trade)),
        FeedEvent::LiveBatch(trades) | FeedEvent::Backfilled(trades) => of(trades),
        FeedEvent::Continuity(continuity) => continuity.gap,
        _ => None,
    }
}

impl TapeOut {
    pub(crate) fn new(events_tx: mpsc::Sender<FeedEvent>) -> Self {
        Self {
            events_tx,
            heard_ms: None,
            lost: None,
        }
    }

    /// Deliver `event`, or remember the stretch it covers as lost.
    pub(crate) fn send(&mut self, symbol: &str, event: FeedEvent) {
        let span = span(&event);
        if self.mark_gap() && !matches!(self.events_tx.try_send(event), Err(TrySendError::Full(_)))
        {
            if let Some(span) = span {
                self.heard_ms = self.heard_ms.max(Some(span.to_ms));
            }
            return;
        }
        let Some(span) = span else {
            return;
        };
        match &mut self.lost {
            Some(lost) => {
                lost.from_ms = lost.from_ms.min(span.from_ms);
                lost.to_ms = lost.to_ms.max(span.to_ms);
            }
            None => {
                warn!(
                    symbol,
                    "subscriber's channel full; the prints lost are marked as a gap"
                );
                // From the last print it did hear, so the seam has two sides.
                let from_ms = (self.heard_ms).map_or(span.from_ms, |ms| ms.min(span.from_ms));
                self.lost = Some(FeedGap {
                    from_ms,
                    to_ms: span.to_ms,
                });
            }
        }
    }

    /// Tell the gap owed, if any; `false` while there is still no room.
    pub(crate) fn mark_gap(&mut self) -> bool {
        let Some(gap) = self.lost else {
            return true;
        };
        let told = FeedEvent::Continuity(FeedContinuity::unrecorded(gap));
        if let Err(TrySendError::Full(_)) = self.events_tx.try_send(told) {
            return false;
        }
        self.lost = None;
        self.heard_ms = Some(gap.to_ms);
        true
    }
}

#[cfg(test)]
#[path = "tape_out_tests.rs"]
mod tape_out_tests;
