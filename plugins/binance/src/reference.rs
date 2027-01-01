//! The venue's references for one symbol: its price tick, once, and the day's
//! open, kept current.

use quantick_plugin_kit::day::{DAY_MS, keep_open};
use quantick_plugin_kit::session::quote;
use quantick_plugin_protocol::{Decimal, PluginToHostMsg};
use tracing::warn;

use crate::depth::{BinanceDepthHttp, DepthSnapshotSource as _};
use crate::klines::{BinanceKlineHttp, KLINE_INTERVAL_1D, fetch_history};
use crate::outbound::Outbound;

/// The quote that names `symbol`'s tick and nothing else.
#[must_use]
pub fn tick_quote(symbol: &str, tick: Decimal) -> PluginToHostMsg {
    quote(symbol, 0, Some(tick), None)
}

/// The venue's own price precision, asked at subscribe: its `PRICE_FILTER`
/// tick. A read that fails is repaired by the book's, on every capture.
pub async fn price_tick(symbol: String, http: BinanceDepthHttp, out: Outbound) {
    match http.fetch_price_step(&symbol).await {
        Ok(Some(tick)) => {
            out.send(tick_quote(&symbol, tick)).await;
        }
        Ok(None) => {}
        Err(error) => warn!(symbol, %error, "no price tick"),
    }
}

/// Keep the day's open current until the task is dropped.
pub async fn day_opens(symbol: String, klines: BinanceKlineHttp, out: Outbound) {
    let (klines, symbol, out) = (&klines, &symbol, &out);
    let read = |from_ms, to_ms| async move {
        let day = fetch_history(klines, symbol, KLINE_INTERVAL_1D, DAY_MS, from_ms, to_ms).await;
        day.bars
            .iter()
            .map(|bar| (bar.open_time, bar.open))
            .collect()
    };
    keep_open(read, |day_start, open| async move {
        let reference = quote(symbol, day_start, None, Some(open));
        out.send(reference).await.is_some()
    })
    .await;
}
