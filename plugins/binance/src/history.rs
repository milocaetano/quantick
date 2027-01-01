//! The candle requests of one symbol, answered one at a time, newest slice
//! first.

use quantick_plugin_protocol::PluginToHostMsg;
use tokio::sync::mpsc::{Sender, UnboundedReceiver};
use tracing::warn;

use crate::klines::{Bar, BinanceKlineHttp, KlineSource, fetch_history, kline_interval_for};
use quantick_plugin_kit::candles;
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
    let (symbol, interval_ms) = (&request.symbol, request.interval_ms);
    candles::answer(request, out, now_ms, |from_ms, to_ms| async move {
        let history = fetch_history(source, symbol, interval, interval_ms, from_ms, to_ms).await;
        let bars = history.bars.iter().map(Bar::wire).collect();
        (bars, history.complete)
    })
    .await
}
