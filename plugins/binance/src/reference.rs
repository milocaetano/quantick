//! The venue's references for one symbol: its price tick, once, and the day's
//! open, kept current.

use std::time::{SystemTime, UNIX_EPOCH};

use quantick_plugin_protocol::{Decimal, PluginDataMode, PluginToHostMsg};
use tracing::warn;

use crate::day::{after_read, utc_day_start};
use crate::depth::{BinanceDepthHttp, DepthSnapshotSource as _};
use crate::klines::{BinanceKlineHttp, DAY_MS, KLINE_INTERVAL_1D, fetch_history};
use crate::outbound::Outbound;

/// Now, in epoch milliseconds.
#[must_use]
pub fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn quote(
    symbol: &str,
    timestamp_ms: i64,
    tick_size: Option<Decimal>,
    day_open: Option<Decimal>,
) -> PluginToHostMsg {
    PluginToHostMsg::QuoteReference {
        symbol: symbol.to_owned(),
        timestamp_ms,
        prev_close: None,
        open: None,
        high: None,
        low: None,
        last: None,
        tick_size,
        data_mode: PluginDataMode::Unknown,
        day_open,
    }
}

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
    loop {
        let asked = wall_clock_ms();
        let day = fetch_history(
            &klines,
            &symbol,
            KLINE_INTERVAL_1D,
            DAY_MS,
            utc_day_start(asked),
            asked,
        )
        .await;
        let (open, wait) = after_read(&day.bars, asked, wall_clock_ms());
        if let Some((day_start, open)) = open
            && out
                .send(quote(&symbol, day_start, None, Some(open)))
                .await
                .is_none()
        {
            return;
        }
        tokio::time::sleep(wait).await;
    }
}
