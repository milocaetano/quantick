//! The local rates store kept filled: each configured pair's daily closes
//! fetched from its venue and written where a merged report reads them.
//!
//! The report never fetches. It reads `quantick_trading::rates::RateStore`
//! from disk and converts only with what it finds; this module is the other
//! half, run once at startup off the window's thread. A pair's venue is the
//! provider id of the plugin asked for its candles; with none on, the rate is
//! logged as missing, a fetch that fails leaves the store as it was, and a store that does not parse is never written
//! over: the trader's file is not ours to discard.

use std::path::{Path, PathBuf};

use quantick_engine::Bar;
use quantick_sources::plugin::PluginCapabilityKind;
use quantick_trading::rates::{RatePair, RateStore};

use crate::plugin::{self, CandlesError};

/// How far back the daily closes are fetched: a year and a margin.
pub const RATE_DAYS: i64 = 400;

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

/// Fetch every pair's daily closes once, in the background, and write them
/// into the store at `path`. Nothing to fetch spawns nothing.
pub fn refresh_in_background(path: PathBuf, pairs: &[RatePair]) {
    if pairs.is_empty() {
        return;
    }
    let pairs = pairs.to_vec();
    plugin::plugin_runtime().spawn(async move {
        let mut fetched = Vec::new();
        for pair in pairs {
            match daily_closes(&pair).await {
                Ok(bars) => fetched.push((pair, bars)),
                Err(reason) => {
                    tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", venue = %pair.venue, symbol = %pair.symbol, %reason, "rate missing");
                }
            }
        }
        write(&path, &fetched, crate::clock::wall_clock_ms());
    });
}

/// The daily candles of `pair`, asked of the installed plugin that answers
/// for its venue.
async fn daily_closes(pair: &RatePair) -> Result<Vec<Bar>, CandlesError> {
    let venue = pair.venue.to_ascii_lowercase();
    let market_data = PluginCapabilityKind::MarketData;
    let (manifest, install_dir) = plugin::installed(&venue)
        .filter(|(manifest, _)| manifest.capabilities.contains(&market_data))
        .ok_or_else(|| CandlesError::NoPlugin(venue.clone()))?;
    let asked = (DAY_MS, RATE_DAYS * DAY_MS);
    let (bars, complete) = plugin::candles(&manifest, &install_dir, &pair.symbol, asked).await?;
    if !complete {
        tracing::warn!(target: "quantick::feed", event_code = "RATES_FETCH", venue = %venue, symbol = %pair.symbol, "the venue's daily closes came short");
    }
    Ok(bars)
}

/// Merge `fetched` into the store at `path`, replaced durably; a session that
/// writes no store leaves it alone.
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
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| quantick_workspace::durable_file::replace(path, store.to_text()));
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
