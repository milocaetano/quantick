//! Reconnecting live feed: exponential backoff + continuity tracking.
//!
//! Wraps the single-connection [`run_agg_trade_stream`](crate::stream) in a loop
//! that reconnects on drop or error, backing off exponentially (with jitter) so
//! a persistent outage doesn't hammer Binance. A single [`ContinuityTracker`]
//! lives across reconnects, so a gap that opens *during* a disconnect is
//! detected when the stream resumes.

use std::time::Duration;

use tokio::sync::{mpsc::Sender, watch};
use tracing::{info, warn};

use quantick_engine::Trade;
use quantick_sources::reconnect::Backoff;

use crate::continuity::ContinuityTracker;
use crate::stream::run_agg_trade_stream;

/// Run the live aggTrade feed forever, reconnecting with backoff.
///
/// Forwards trades to `tx`, tracking continuity across reconnects. A healthy
/// connection (one that forwarded at least one trade) resets the backoff, so
/// only sustained failure escalates the delay. A connection silent for
/// `idle_timeout` ends with an error and reconnects like any other. Returns
/// when the consumer drops the receiver.
pub async fn run_with_reconnect(
    url: &str,
    tx: &Sender<Trade>,
    connected: &watch::Sender<bool>,
    mut backoff: Backoff,
    idle_timeout: Duration,
) {
    let mut tracker = ContinuityTracker::new();
    loop {
        match run_agg_trade_stream(url, tx, &mut tracker, connected, idle_timeout).await {
            Ok(forwarded) => {
                if forwarded > 0 {
                    backoff.reset();
                }
                if tx.is_closed() {
                    info!(target: "quantick::feed", "consumer gone; stopping reconnect loop");
                    return;
                }
                info!(target: "quantick::feed", forwarded, "stream ended cleanly; reconnecting");
            }
            Err(error) => {
                warn!(target: "quantick::feed", %error, "stream error; reconnecting");
            }
        }
        if tx.is_closed() {
            return;
        }
        // The websocket ended; publish that fact before waiting or attempting
        // another connection. Trade silence is never used as a proxy.
        let _ = connected.send(false);
        let delay = backoff.next_delay();
        info!(
            target: "quantick::feed",
            attempt = backoff.attempt(),
            delay_ms = delay.as_millis() as u64,
            "backing off before reconnect"
        );
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
#[path = "reconnect_tests.rs"]
mod reconnect_tests;
