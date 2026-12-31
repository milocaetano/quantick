//! The candle requests of one symbol, answered one at a time, newest slice
//! first.

use quantick_plugin_protocol::PluginToHostMsg;
use tokio::sync::mpsc::{Sender, UnboundedReceiver};
use tracing::warn;

use crate::klines::{BinanceKlineHttp, KlineSource, fetch_history, kline_interval_for};
use crate::plan::plan;
pub use quantick_plugin_kit::candles::{CandleRequest, SLICE_MS};

/// Answer every request in turn until a channel closes.
pub async fn serve(
    source: BinanceKlineHttp,
    mut requests: UnboundedReceiver<CandleRequest>,
    out: Sender<PluginToHostMsg>,
    now_ms: fn() -> i64,
) {
    while let Some(request) = requests.recv().await {
        if answer(&source, &request, &out, now_ms).await.is_none() {
            return;
        }
    }
}

/// `None` once nothing listens. Every request is answered, the failed ones too:
/// the chart's spinner waits for the last frame.
async fn answer<S: KlineSource>(
    source: &S,
    request: &CandleRequest,
    out: &Sender<PluginToHostMsg>,
    now_ms: fn() -> i64,
) -> Option<()> {
    let Some(interval) = kline_interval_for(request.interval_ms) else {
        warn!(
            interval_ms = request.interval_ms,
            "Binance serves no candles at this interval"
        );
        return out.send(request.frame(Vec::new(), true, true)).await.ok();
    };
    let end_ms = request.before_ms.unwrap_or_else(now_ms);
    // A short slice makes the whole answer incomplete.
    let mut complete = true;
    for window in plan(end_ms, request.span_ms, Some(SLICE_MS)) {
        let history = fetch_history(
            source,
            &request.symbol,
            interval,
            request.interval_ms,
            // A page of months or weeks reaches past 1970; no venue opens there.
            window.from_ms.max(0),
            window.to_ms,
        )
        .await;
        complete &= history.complete;
        let candles: Vec<_> = history.bars.iter().map(crate::klines::Bar::wire).collect();
        for frame in request.frames(&candles, window.last, complete) {
            out.send(frame).await.ok()?;
        }
    }
    Some(())
}
