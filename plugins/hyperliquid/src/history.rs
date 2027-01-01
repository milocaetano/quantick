//! The candle requests of every tab, answered one at a time, newest slice
//! first.

use quantick_plugin_protocol::PluginToHostMsg;
use tokio::sync::mpsc::{Sender, UnboundedReceiver};
use tracing::warn;

use crate::candles::{candle_interval_for, fetch_history};
use quantick_plugin_kit::candles;
pub use quantick_plugin_kit::candles::{CandleRequest, SLICE_MS};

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
    let coin = crate::coin(&request.symbol);
    let (coin, interval_ms) = (&coin, request.interval_ms);
    candles::answer(request, out, now_ms, |from_ms, to_ms| async move {
        match fetch_history(url, coin, interval, interval_ms, from_ms, to_ms).await {
            Ok(history) => (history.bars, history.complete),
            Err(error) => {
                warn!(coin, %error, "could not fetch candle history");
                (Vec::new(), false)
            }
        }
    })
    .await
}
