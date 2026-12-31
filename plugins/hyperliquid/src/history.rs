//! The candle requests of every tab, answered one at a time, newest slice
//! first.

use quantick_plugin_protocol::{PluginCandleWire, PluginToHostMsg};
use tokio::sync::mpsc::{Sender, UnboundedReceiver};
use tracing::warn;

use crate::candles::{candle_interval_for, fetch_history};
use crate::plan::plan;

/// How much of a span one slice covers: two days, so the chart fills from the
/// right while the rest is read.
pub const SLICE_MS: i64 = 2 * crate::candles::DAY_MS;

/// Candles of one frame, well under the host's line limit.
pub const CANDLES_PER_FRAME: usize = 5_000;

/// One `fetch_ohlcv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandleRequest {
    pub request_id: u64,
    pub symbol: String,
    pub interval_ms: i64,
    pub span_ms: i64,
    pub before_ms: Option<i64>,
}

impl CandleRequest {
    fn frame(
        &self,
        candles: Vec<PluginCandleWire>,
        is_last: bool,
        incomplete: bool,
    ) -> PluginToHostMsg {
        PluginToHostMsg::OhlcvHistory {
            request_id: self.request_id,
            symbol: self.symbol.clone(),
            interval_ms: self.interval_ms,
            candles,
            is_last,
            incomplete,
        }
    }

    /// The frames of one slice: newest first, only the request's very last one
    /// saying so.
    #[must_use]
    pub fn frames(
        &self,
        candles: &[PluginCandleWire],
        last_slice: bool,
        complete: bool,
    ) -> Vec<PluginToHostMsg> {
        let mut frames: Vec<_> = (candles.rchunks(CANDLES_PER_FRAME))
            .map(|chunk| self.frame(chunk.to_vec(), false, false))
            .collect();
        if frames.is_empty() {
            frames.push(self.frame(Vec::new(), false, false));
        }
        if let Some(PluginToHostMsg::OhlcvHistory {
            is_last,
            incomplete,
            ..
        }) = frames.last_mut()
        {
            *is_last = last_slice;
            *incomplete = last_slice && !complete;
        }
        frames
    }
}

/// Answer every request in turn until a channel closes.
pub async fn serve(
    url: String,
    mut requests: UnboundedReceiver<CandleRequest>,
    out: Sender<PluginToHostMsg>,
    now_ms: fn() -> i64,
) {
    while let Some(request) = requests.recv().await {
        if answer(&url, &request, &out, now_ms).await.is_none() {
            return;
        }
    }
}

/// `None` once nothing listens. Every request is answered, the failed ones too:
/// the chart's spinner waits for the last frame.
async fn answer(
    url: &str,
    request: &CandleRequest,
    out: &Sender<PluginToHostMsg>,
    now_ms: fn() -> i64,
) -> Option<()> {
    let Some(interval) = candle_interval_for(request.interval_ms) else {
        warn!(
            interval_ms = request.interval_ms,
            "Hyperliquid serves no candles at this interval"
        );
        return out.send(request.frame(Vec::new(), true, true)).await.ok();
    };
    let coin = request.symbol.to_uppercase();
    let end_ms = request.before_ms.unwrap_or_else(now_ms);
    // A short or failed slice makes the whole answer incomplete.
    let mut complete = true;
    for window in plan(end_ms, request.span_ms, Some(SLICE_MS)) {
        let fetched = fetch_history(
            url,
            &coin,
            interval,
            request.interval_ms,
            // A page of months or weeks reaches past 1970; no venue opens there.
            window.from_ms.max(0),
            window.to_ms,
        )
        .await;
        let candles = match fetched {
            Ok(history) => {
                complete &= history.complete;
                history.bars
            }
            Err(error) => {
                warn!(coin, %error, "could not fetch candle history");
                complete = false;
                Vec::new()
            }
        };
        for frame in request.frames(&candles, window.last, complete) {
            out.send(frame).await.ok()?;
        }
    }
    Some(())
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;
