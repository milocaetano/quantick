//! Venue-native candle history over Binance's public `klines` endpoint.
//!
//! The tape backfill next door answers "what just happened"; this answers "what
//! has been happening", and a quarter of one-minute candles is a different
//! shape of problem: ~130 sequential pages rather than a handful, against an
//! endpoint that will start refusing if pushed. So this module owns the two
//! things [`crate::backfill`] never needed — a page budget and a retry policy —
//! and gives back a **partial** result rather than nothing when it runs out of
//! either. A chart showing six weeks and saying so beats a chart showing
//! nothing because week seven timed out.
//!
//! The HTTP layer sits behind [`KlineSource`] so the paging, dedup and mapping
//! are unit-testable without a network, exactly as [`crate::backfill`] does it.
//!
//! # What a candle can and cannot say
//!
//! Binance is the one venue here that publishes an aggressor split: field 9 of
//! a kline is the taker-buy base volume, so `buy_volume` is the venue's own
//! number and `sell_volume` is the rest of the candle. Both are exact, and
//! [`Bar::delta`] over these bars means what it says — unlike the other
//! providers, where the split does not exist and each side carries half.

use std::collections::BTreeMap;
use std::time::Duration;

use quantick_engine::Bar;
use rust_decimal::Decimal;
use serde_json::Value;
use tracing::{debug, info, warn};

use crate::backfill::{BINANCE_REST_BASE, FeedError, MAX_PAGE_LIMIT};

/// The intraday interval quantick asks for; everything longer is folded
/// locally.
pub const KLINE_INTERVAL_1M: &str = "1m";

/// The daily interval quantick asks for when a chart is cut at a day or
/// longer. Binance opens a `1d` kline at 00:00 UTC.
pub const KLINE_INTERVAL_1D: &str = "1d";

/// Milliseconds in the [`KLINE_INTERVAL_1M`] bucket.
pub const ONE_MINUTE_MS: i64 = 60_000;

/// Every kline interval Binance serves, by its length; a calendar month by
/// the engine's nominal month, which Binance opens on the 1st at 00:00 UTC
/// as the engine does. A week opens on Monday on both sides.
const KLINE_INTERVALS: [(i64, &str); 15] = [
    (ONE_MINUTE_MS, "1m"),
    (3 * ONE_MINUTE_MS, "3m"),
    (5 * ONE_MINUTE_MS, "5m"),
    (15 * ONE_MINUTE_MS, "15m"),
    (30 * ONE_MINUTE_MS, "30m"),
    (60 * ONE_MINUTE_MS, "1h"),
    (2 * 60 * ONE_MINUTE_MS, "2h"),
    (4 * 60 * ONE_MINUTE_MS, "4h"),
    (6 * 60 * ONE_MINUTE_MS, "6h"),
    (8 * 60 * ONE_MINUTE_MS, "8h"),
    (12 * 60 * ONE_MINUTE_MS, "12h"),
    (quantick_engine::time_bucket::DAY_MS, "1d"),
    (3 * quantick_engine::time_bucket::DAY_MS, "3d"),
    (quantick_engine::time_bucket::WEEK_MS, "1w"),
    (quantick_engine::time_bucket::CALENDAR_MONTH_MS, "1M"),
];

/// The kline interval serving candles `interval_ms` long, or `None` for a
/// length Binance does not serve.
#[must_use]
pub fn kline_interval_for(interval_ms: i64) -> Option<&'static str> {
    KLINE_INTERVALS
        .iter()
        .find(|(length, _)| *length == interval_ms)
        .map(|(_, name)| *name)
}

/// Pause between pages.
///
/// Not a rate limit so much as a manner. A week of one-minute candles is
/// about 11 pages at weight 2 apiece, and a trader paging back to a quarter
/// asks for thirteen such runs — still a small fraction of the 6 000 weight
/// per minute Binance allows, so the budget is never the binding constraint.
/// What this avoids is the burst: requests fired back to back look like
/// something worth throttling, and being throttled costs far more than the
/// second apiece this spends.
const PAGE_DELAY: Duration = Duration::from_millis(25);

/// How many times one page may be retried after a rate-limit refusal.
///
/// Small on purpose. A 429 that survives three honoured `Retry-After` waits is
/// not a blip, and the useful response then is to hand back what was collected
/// and say how far it reached — not to keep a chart waiting on a venue that
/// has already said no three times.
const MAX_PAGE_RETRIES: u32 = 3;

/// Longest a `Retry-After` will be honoured before it is treated as a refusal.
///
/// Binance answers an IP ban (418) with waits measured in minutes. Sleeping
/// through one would look identical to a hung chart from the outside.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);

/// Fallback wait when a rate-limit response carries no `Retry-After`.
const DEFAULT_RETRY_WAIT: Duration = Duration::from_secs(1);

/// Pages one history fetch may request.
///
/// The span the app asks for is a week (`app`'s `TIME_HISTORY_SPAN_MS`),
/// which at one-minute buckets and 1 000 rows a page is ~11 pages — and a
/// *load older* asks for another such span rather than a longer one, so no
/// single request grows past that. This bound is far above it, so reaching it is
/// never a sign that the request was ambitious — it means the venue is
/// answering in a way that does not advance the cursor, and the loop stops
/// rather than paging forever against it. The `complete` flag carries that out
/// to the caller instead of a silently short series.
const MAX_PAGES: u32 = 512;

/// Positions inside one kline array. Binance documents this as a fixed-order
/// array of mixed types; naming the slots keeps the mapping readable and makes
/// an added trailing field a non-event.
mod field {
    /// Bucket start, epoch ms.
    pub const OPEN_TIME: usize = 0;
    /// Open price, decimal string.
    pub const OPEN: usize = 1;
    /// High price, decimal string.
    pub const HIGH: usize = 2;
    /// Low price, decimal string.
    pub const LOW: usize = 3;
    /// Close price, decimal string.
    pub const CLOSE: usize = 4;
    /// Base-asset volume over the bucket, decimal string.
    pub const VOLUME: usize = 5;
    /// Bucket end, epoch ms (one millisecond before the next bucket).
    pub const CLOSE_TIME: usize = 6;
    /// Number of trades in the bucket.
    pub const TRADES: usize = 8;
    /// Base-asset volume bought by takers — the aggressor split.
    pub const TAKER_BUY_VOLUME: usize = 9;
    /// Slots this module reads, so a short row is rejected before indexing.
    pub const REQUIRED_LEN: usize = TAKER_BUY_VOLUME + 1;
}

/// One kline, as Binance sends it.
///
/// Prices and volumes stay decimal **strings** here and become [`Decimal`] in
/// [`Kline::to_bar`], so a malformed number is a mapping decision with a place
/// to be counted rather than an opaque deserialisation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kline {
    /// Bucket start, epoch ms.
    pub open_time: i64,
    /// Bucket end as the venue reports it, epoch ms.
    pub close_time: i64,
    /// Open price.
    pub open: String,
    /// High price.
    pub high: String,
    /// Low price.
    pub low: String,
    /// Close price.
    pub close: String,
    /// Base-asset volume over the bucket.
    pub volume: String,
    /// Base-asset volume bought by takers.
    pub taker_buy_volume: String,
    /// Trades aggregated into the bucket.
    pub trades: u64,
}

impl Kline {
    /// Map to an engine [`Bar`] covering `interval_ms`, or `None` when the row
    /// is empty or incoherent.
    ///
    /// `close_time` is computed from the bucket rather than copied from the
    /// venue, so every provider's candles carry the same rule — the fixture
    /// test in this module pins that Binance's own value agrees.
    #[must_use]
    pub fn to_bar(&self, interval_ms: i64) -> Option<Bar> {
        let open = decimal(&self.open)?;
        let high = decimal(&self.high)?;
        let low = decimal(&self.low)?;
        let close = decimal(&self.close)?;
        let volume = Decimal::from_str_exact(&self.volume).ok()?;
        let taker_buy = Decimal::from_str_exact(&self.taker_buy_volume).ok()?;

        // An interval Binance reports with no volume is dropped, following the
        // engine's empty-interval rule: the gap is the honest record that
        // nothing traded, where a carried-forward price would be an invention.
        if volume <= Decimal::ZERO {
            return None;
        }
        // More bought by takers than traded in total is not a candle; charting
        // it would put a negative sell volume on the screen.
        if taker_buy < Decimal::ZERO || taker_buy > volume {
            return None;
        }
        if high < low || open > high || open < low || close > high || close < low {
            return None;
        }

        Some(Bar {
            open_time: self.open_time,
            close_time: self.open_time.saturating_add(interval_ms.saturating_sub(1)),
            open,
            high,
            low,
            close,
            // The venue's own aggressor split: exact on both sides, and the
            // reason delta means something here and nowhere else.
            buy_volume: taker_buy,
            sell_volume: volume.saturating_sub(taker_buy),
            trade_count: self.trades,
        })
    }
}

/// Parse a positive decimal, rejecting the prices no instrument trades at.
fn decimal(text: &str) -> Option<Decimal> {
    let value = Decimal::from_str_exact(text).ok()?;
    (value > Decimal::ZERO).then_some(value)
}

/// Read one kline row out of the venue's mixed-type array.
fn row_to_kline(row: &Value) -> Option<Kline> {
    let row = row.as_array()?;
    if row.len() < field::REQUIRED_LEN {
        return None;
    }
    let text = |index: usize| row.get(index)?.as_str().map(str::to_owned);
    Some(Kline {
        open_time: row.get(field::OPEN_TIME)?.as_i64()?,
        close_time: row.get(field::CLOSE_TIME)?.as_i64()?,
        open: text(field::OPEN)?,
        high: text(field::HIGH)?,
        low: text(field::LOW)?,
        close: text(field::CLOSE)?,
        volume: text(field::VOLUME)?,
        taker_buy_volume: text(field::TAKER_BUY_VOLUME)?,
        trades: row.get(field::TRADES)?.as_u64()?,
    })
}

/// Parse a `GET /api/v3/klines` body.
///
/// Rows that do not have the documented shape are skipped rather than failing
/// the page: one unreadable candle in a quarter is a gap, and losing the other
/// 129 999 to it would be the worse trade. Only a body that is not a JSON array
/// at all is an error.
///
/// # Errors
///
/// Returns [`FeedError::Decode`] when the body is not a JSON array.
pub fn parse_klines(json: &str) -> Result<Vec<Kline>, FeedError> {
    let rows: Value = serde_json::from_str(json).map_err(|e| FeedError::Decode(e.to_string()))?;
    let rows = rows
        .as_array()
        .ok_or_else(|| FeedError::Decode("klines body is not a JSON array".to_string()))?;
    Ok(rows.iter().filter_map(row_to_kline).collect())
}

/// A source of kline pages, following Binance's `klines` semantics.
///
/// `fetch(symbol, interval, start_ms, end_ms, limit)` returns up to `limit`
/// candles whose open time falls in `[start_ms, end_ms]`, ascending.
///
/// As with [`crate::backfill::AggTradeSource`], the `async fn` is only ever
/// used through static dispatch, so `Send`-ness is decided at the concrete call
/// site.
#[allow(async_fn_in_trait)]
pub trait KlineSource {
    /// Fetch one page of klines. See the [trait docs](KlineSource).
    ///
    /// # Errors
    ///
    /// Returns [`FeedError::RateLimited`] when the venue asks us to back off,
    /// and other [`FeedError`] variants on transport, status or decode failure.
    async fn fetch(
        &self,
        symbol: &str,
        interval: &str,
        start_ms: i64,
        end_ms: i64,
        limit: u32,
    ) -> Result<Vec<Kline>, FeedError>;
}

/// The real Binance klines source.
#[derive(Debug, Clone)]
pub struct BinanceKlineHttp {
    base_url: String,
    client: reqwest::Client,
    market: crate::BinanceMarket,
}

impl BinanceKlineHttp {
    /// A source pointing at the public Binance REST base URL.
    #[must_use]
    pub fn new() -> Self {
        Self::with_base_url(BINANCE_REST_BASE)
    }

    /// A source pointing at a custom base URL (for a proxy or a test server).
    #[must_use]
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self::with_market_base(crate::BinanceMarket::Spot, base_url)
    }

    /// Public candle source for this market.
    #[must_use]
    pub fn for_market(market: crate::BinanceMarket) -> Self {
        Self::with_market_base(market, market.rest_base())
    }

    /// Market routing with a custom origin for transport fixtures.
    #[must_use]
    pub fn with_market_base(market: crate::BinanceMarket, base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            client: reqwest::Client::new(),
            market,
        }
    }
}

impl Default for BinanceKlineHttp {
    fn default() -> Self {
        Self::new()
    }
}

/// HTTP statuses Binance uses to say "stop": 429 asks, 418 has stopped asking.
const STATUS_TOO_MANY_REQUESTS: u16 = 429;
const STATUS_IM_A_TEAPOT: u16 = 418;

impl KlineSource for BinanceKlineHttp {
    async fn fetch(
        &self,
        symbol: &str,
        interval: &str,
        start_ms: i64,
        end_ms: i64,
        limit: u32,
    ) -> Result<Vec<Kline>, FeedError> {
        let limit = limit.min(MAX_PAGE_LIMIT);
        let url = format!("{}{}/klines", self.base_url, self.market.rest_prefix());
        let query: Vec<(&str, String)> = vec![
            ("symbol", self.market.wire_symbol(symbol)),
            ("interval", interval.to_string()),
            ("startTime", start_ms.to_string()),
            ("endTime", end_ms.to_string()),
            ("limit", limit.to_string()),
        ];
        debug!(target: "quantick::feed", symbol, interval, start_ms, end_ms, limit, "fetching klines page");

        let resp = self
            .client
            .get(&url)
            .query(&query)
            .send()
            .await
            .map_err(|e| FeedError::Http(e.to_string()))?;
        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let body = resp
            .text()
            .await
            .map_err(|e| FeedError::Http(e.to_string()))?;

        if status.as_u16() == STATUS_TOO_MANY_REQUESTS || status.as_u16() == STATUS_IM_A_TEAPOT {
            return Err(FeedError::RateLimited { retry_after });
        }
        if !status.is_success() {
            warn!(target: "quantick::feed", %status, symbol, "klines request returned non-success");
            return Err(FeedError::Http(format!("HTTP {status}: {body}")));
        }
        parse_klines(&body)
    }
}

/// What a history fetch came back with, and whether it is the whole span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KlineHistory {
    /// Candles, ascending by `open_time`, deduplicated.
    pub bars: Vec<Bar>,
    /// Whether the requested span was covered end to end.
    ///
    /// False means the venue stopped answering partway and these bars are what
    /// was collected before that. Kept as a field rather than inferred from the
    /// bar count, which cannot tell a short answer from a quiet market.
    pub complete: bool,
}

/// Fetch `interval_ms` candles covering `[from_ms, to_ms]`, ascending.
///
/// Pages forward from `from_ms`, merging through a [`BTreeMap`] keyed by open
/// time so repeated buckets across page boundaries settle deterministically and
/// the result needs no sort. Stops early — with `complete: false` — when the
/// venue refuses past [`MAX_PAGE_RETRIES`], and logs how far it reached.
pub async fn fetch_history<S: KlineSource>(
    source: &S,
    symbol: &str,
    interval: &str,
    interval_ms: i64,
    from_ms: i64,
    to_ms: i64,
) -> KlineHistory {
    let mut bars: BTreeMap<i64, Bar> = BTreeMap::new();
    let mut cursor = from_ms;
    let mut pages = 0_u32;
    let mut dropped = 0_u64;
    let mut complete = true;

    while cursor <= to_ms && pages < MAX_PAGES {
        let page = match fetch_page_with_retries(source, symbol, interval, cursor, to_ms).await {
            Ok(page) => page,
            Err(error) => {
                warn!(
                    target: "quantick::feed",
                    schema_version = 1_u8,
                    event_code = "BINANCE_OHLCV_INCOMPLETE",
                    symbol,
                    interval,
                    pages,
                    collected = bars.len(),
                    reached_ms = cursor,
                    requested_to_ms = to_ms,
                    %error,
                    action = "return_partial",
                    "candle history stopped short; returning what was collected"
                );
                complete = false;
                break;
            }
        };
        pages = pages.saturating_add(1);
        if page.is_empty() {
            break; // the venue has nothing further in this span
        }

        let mut newest = cursor;
        for kline in &page {
            newest = newest.max(kline.open_time);
            match kline.to_bar(interval_ms) {
                Some(bar) => {
                    bars.insert(bar.open_time, bar);
                }
                None => dropped = dropped.saturating_add(1),
            }
        }
        // Step past the newest bucket seen. A venue that returned nothing newer
        // than the cursor would otherwise re-request the same page forever.
        let next = newest.saturating_add(interval_ms);
        if next <= cursor {
            break;
        }
        cursor = next;
        if cursor <= to_ms {
            tokio::time::sleep(PAGE_DELAY).await;
        }
    }

    if pages >= MAX_PAGES && cursor <= to_ms {
        warn!(
            target: "quantick::feed",
            schema_version = 1_u8,
            event_code = "BINANCE_OHLCV_PAGE_BUDGET_SPENT",
            symbol,
            interval,
            max_pages = MAX_PAGES,
            collected = bars.len(),
            reached_ms = cursor,
            requested_to_ms = to_ms,
            action = "return_partial",
            "the page budget ran out before the span did; the venue is not advancing"
        );
        complete = false;
    }

    info!(
        target: "quantick::feed",
        schema_version = 1_u8,
        event_code = "BINANCE_OHLCV_READY",
        symbol,
        interval,
        pages,
        bars = bars.len(),
        // Empty or incoherent buckets, counted rather than quietly absent.
        dropped,
        complete,
        "candle history fetched"
    );
    KlineHistory {
        bars: bars.into_values().collect(),
        complete,
    }
}

/// One page, honouring `Retry-After` up to [`MAX_PAGE_RETRIES`] times.
async fn fetch_page_with_retries<S: KlineSource>(
    source: &S,
    symbol: &str,
    interval: &str,
    start_ms: i64,
    end_ms: i64,
) -> Result<Vec<Kline>, FeedError> {
    let mut attempt = 0_u32;
    loop {
        let error = match source
            .fetch(symbol, interval, start_ms, end_ms, MAX_PAGE_LIMIT)
            .await
        {
            Ok(page) => return Ok(page),
            Err(error) => error,
        };
        let FeedError::RateLimited { retry_after } = error else {
            return Err(error);
        };
        attempt = attempt.saturating_add(1);
        if attempt > MAX_PAGE_RETRIES {
            return Err(FeedError::RateLimited { retry_after });
        }
        // A wait longer than the cap is a ban, not a queue: honouring it would
        // be indistinguishable from a hung chart.
        let wait = retry_after.unwrap_or(DEFAULT_RETRY_WAIT);
        if wait > MAX_RETRY_WAIT {
            return Err(FeedError::RateLimited { retry_after });
        }
        warn!(
            target: "quantick::feed",
            schema_version = 1_u8,
            event_code = "BINANCE_RATE_LIMITED",
            symbol,
            interval,
            start_ms,
            attempt,
            max_attempts = MAX_PAGE_RETRIES,
            wait_ms = wait.as_millis() as u64,
            action = "wait_and_retry",
            "the venue asked us to slow down"
        );
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
#[path = "klines_tests.rs"]
mod klines_tests;
