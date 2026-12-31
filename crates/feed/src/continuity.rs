//! Ordered, provider-neutral evidence of incomplete feed delivery: how the
//! MT5 bridge's sequence becomes the [`FeedContinuity`] the host publishes.

use quantick_engine::Trade;
use quantick_feed_mt5::SeqAnomaly;
use quantick_sources::feed_event::{FeedContinuity, FeedGap};

#[cfg(test)]
mod tests;

/// The continuity an MT5 sequence anomaly reports, between the last print
/// before it and the one that revealed it.
pub(crate) fn from_mt5(anomaly: SeqAnomaly, from_ms: i64, to_ms: i64) -> FeedContinuity {
    match anomaly {
        SeqAnomaly::Gap { missing, .. } => FeedContinuity {
            gap: (to_ms >= from_ms).then_some(FeedGap { from_ms, to_ms }),
            missing_messages: Some(missing),
            non_monotonic: false,
        },
        SeqAnomaly::NotMonotonic { .. } => FeedContinuity {
            gap: None,
            missing_messages: Some(0),
            non_monotonic: true,
        },
    }
}

/// Session-scoped MT5 IDs cannot establish continuity across a new connection.
/// Label the first resumed print with unknown loss, never a guessed count.
#[inline]
pub(crate) fn mt5_reconnect_gap(
    trade: &Trade,
    pending_gap: &mut Option<i64>,
) -> Option<FeedContinuity> {
    pending_gap.take().map(|from_ms| FeedContinuity {
        gap: (trade.timestamp_ms >= from_ms).then_some(FeedGap {
            from_ms,
            to_ms: trade.timestamp_ms,
        }),
        missing_messages: None,
        non_monotonic: false,
    })
}
