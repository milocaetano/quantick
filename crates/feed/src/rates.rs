//! The local rates store kept filled: each configured pair's daily closes
//! fetched from its venue and written where a merged report reads them.
//!
//! The report never fetches. It reads `quantick_trading::rates::RateStore`
//! from disk and converts only with what it finds; this module is the other
//! half, run once at startup on a thread of its own. A pair whose venue this
//! build cannot fetch from is logged and skipped, a fetch that fails leaves
//! the store as it was, and a store that does not parse is never written
//! over: the trader's file is not ours to discard.

use std::path::{Path, PathBuf};

use quantick_engine::Bar;
use quantick_feed_binance::{BinanceKlineHttp, BinanceMarket, KLINE_INTERVAL_1D, fetch_history};
use quantick_trading::rates::{RatePair, RateStore};

/// How far back the daily closes are fetched: a year and a margin, inside
/// one page of Binance's klines.
pub const RATE_DAYS: i64 = 400;

/// The venue token a pair names for Binance's spot market.
pub const BINANCE: &str = "binance";

const DAY_MS: i64 = 86_400_000;

/// Fold a venue's daily candles for `pair` into `store`: each close is the
/// rate of its candle's UTC day. A candle still open at `now_ms` has no
/// close yet, only a last price, and is left out: that day reads as having
/// no rate until a later fetch finds it closed. Answers how many days were
/// recorded.
pub fn record(store: &mut RateStore, pair: &RatePair, bars: &[Bar], now_ms: i64) -> usize {
    bars.iter()
        .filter(|bar| bar.close_time < now_ms)
        .filter(|bar| store.record_daily_close(pair, bar.open_time, bar.close))
        .count()
}

/// Fetch every pair's daily closes once, on a background thread, and write
/// them into the store at `path`. Nothing to fetch spawns nothing.
pub fn refresh_in_background(path: PathBuf, pairs: &[RatePair]) {
    if pairs.is_empty() {
        return;
    }
    let pairs = pairs.to_vec();
    let spawned = std::thread::Builder::new()
        .name("quantick-rates".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", %error, "no runtime for the rates fetch");
                    return;
                }
            };
            let to_ms = crate::clock::wall_clock_ms();
            let from_ms = to_ms.saturating_sub(RATE_DAYS * DAY_MS);
            let mut fetched = Vec::new();
            for pair in &pairs {
                if !pair.venue.eq_ignore_ascii_case(BINANCE) {
                    tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", venue = %pair.venue, symbol = %pair.symbol, "no rates fetch for this venue");
                    continue;
                }
                let source = BinanceKlineHttp::for_market(BinanceMarket::Spot);
                let history = runtime.block_on(fetch_history(
                    &source,
                    &pair.symbol,
                    KLINE_INTERVAL_1D,
                    DAY_MS,
                    from_ms,
                    to_ms,
                ));
                fetched.push((pair.clone(), history.bars));
            }
            write(&path, &fetched, to_ms);
        });
    if let Err(error) = spawned {
        tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", %error, "rates fetch thread not started");
    }
}

/// Merge `fetched` into the store at `path`, written whole through a
/// temporary file so a crash never leaves half a store.
fn write(path: &Path, fetched: &[(RatePair, Vec<Bar>)], now_ms: i64) {
    let mut store = match std::fs::read_to_string(path) {
        Ok(text) => match RateStore::parse(&text) {
            Ok(store) => store,
            Err(warning) => {
                tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", path = %path.display(), %warning, "rates store left as it is");
                return;
            }
        },
        Err(_) => RateStore::default(),
    };
    let days: usize = fetched
        .iter()
        .map(|(pair, bars)| record(&mut store, pair, bars, now_ms))
        .sum();
    if days == 0 {
        return;
    }
    let temp = path.with_extension("csv.tmp");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temp, store.to_text()))
        .and_then(|()| std::fs::rename(&temp, path));
    match written {
        Ok(()) => {
            tracing::info!(target: "quantick::feed", event_code = "RATES_FETCH", path = %path.display(), days, "rates store refreshed")
        }
        Err(error) => {
            tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", path = %path.display(), %error, "rates store not written")
        }
    }
}

#[cfg(test)]
#[path = "rates_tests.rs"]
mod rates_tests;
