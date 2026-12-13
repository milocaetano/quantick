//! REST backfill of recent historical aggTrades.
//!
//! On startup the chart opens already populated: this fetches the most recent
//! `target` aggregate trades over Binance's public REST endpoint and maps them
//! to engine [`Trade`]s, in ascending `agg_id` order, ready to replay through a
//! bar builder before the live stream takes over.
//!
//! The HTTP layer is abstracted behind [`AggTradeSource`] so the paging and
//! ordering logic is unit-testable without a network; [`BinanceHttp`] is the
//! real implementation, exercised by an `#[ignore]`d live test.

use std::collections::BTreeMap;

use quantick_engine::Trade;
use tracing::{debug, info, instrument, warn};

use crate::BinanceMarket;
use crate::wire::{self, AggTrade, MapError};

/// Binance's public REST base URL.
pub const BINANCE_REST_BASE: &str = "https://api.binance.com";

/// Binance caps `limit` on `aggTrades` at 1000.
pub const MAX_PAGE_LIMIT: u32 = 1000;

/// Something went wrong fetching or decoding feed data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    /// Transport / HTTP-status error (message preserved, reqwest not leaked).
    Http(String),
    /// USD-M aggregate trades older than the public 48-hour retention.
    HistoryExpired,
    /// The response body was not valid aggTrade JSON.
    Decode(String),
    /// A decoded aggTrade could not be mapped to a `Trade`.
    Map(MapError),
    /// The venue asked us to back off: HTTP 429, or 418 once it has stopped
    /// asking. Kept apart from [`Http`](Self::Http) because it is the one
    /// status worth waiting on rather than reporting — see
    /// [`crate::klines::fetch_history`], which honours it.
    RateLimited {
        /// The `Retry-After` the venue named, when it named one.
        retry_after: Option<std::time::Duration>,
    },
    /// The trade websocket delivered no frame at all for this long, so it is
    /// treated as dead and reconnected.
    IdleTimeout(std::time::Duration),
}

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeedError::Http(m) => write!(f, "http error: {m}"),
            FeedError::HistoryExpired => write!(
                f,
                "Binance USD-M aggregate-trade history is restricted to the recent 48 hours"
            ),
            FeedError::Decode(m) => write!(f, "decode error: {m}"),
            FeedError::Map(e) => write!(f, "mapping error: {e}"),
            FeedError::RateLimited { retry_after } => match retry_after {
                Some(wait) => write!(f, "rate limited (retry after {}s)", wait.as_secs()),
                None => write!(f, "rate limited (no retry-after given)"),
            },
            FeedError::IdleTimeout(after) => {
                write!(f, "no websocket frame for {} ms", after.as_millis())
            }
        }
    }
}

impl std::error::Error for FeedError {}

impl From<MapError> for FeedError {
    fn from(e: MapError) -> Self {
        FeedError::Map(e)
    }
}

/// A source of aggTrade pages, following Binance's `aggTrades` semantics.
///
/// `fetch(symbol, from_id, limit)`: with `from_id = None`, returns the most
/// recent `limit` trades; with `from_id = Some(f)`, returns up to `limit` trades
/// with `agg_id >= f`. Results are ascending by `agg_id`.
///
/// The `async fn` here is only ever used through static dispatch (the backfill
/// function is generic over the source), so the future's `Send`-ness is decided
/// at the concrete call site — `BinanceHttp`'s is `Send`, so backfill can be
/// spawned onto a multi-thread runtime.
#[allow(async_fn_in_trait)]
pub trait AggTradeSource {
    /// Fetch one page of aggTrades. See the [trait docs](AggTradeSource).
    ///
    /// # Errors
    ///
    /// Returns [`FeedError`] on transport, status, or decode failure.
    async fn fetch(
        &self,
        symbol: &str,
        from_id: Option<u64>,
        limit: u32,
    ) -> Result<Vec<AggTrade>, FeedError>;
}

/// The real Binance REST source.
#[derive(Debug, Clone)]
pub struct BinanceHttp {
    base_url: String,
    client: reqwest::Client,
    market: BinanceMarket,
}

impl BinanceHttp {
    /// A source pointing at the public Binance REST base URL.
    #[must_use]
    pub fn new() -> Self {
        Self::with_base_url(BINANCE_REST_BASE)
    }

    /// A source pointing at a custom base URL (for a proxy or a test server).
    #[must_use]
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self::with_market_base(BinanceMarket::Spot, base_url)
    }

    /// Public source for a separately sequenced market.
    #[must_use]
    pub fn for_market(market: BinanceMarket) -> Self {
        Self::with_market_base(market, market.rest_base())
    }

    /// Market routing with a custom origin for transport fixtures.
    #[must_use]
    pub fn with_market_base(market: BinanceMarket, base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            client: reqwest::Client::new(),
            market,
        }
    }

    /// The market every request on this client belongs to.
    #[must_use]
    pub fn market(&self) -> BinanceMarket {
        self.market
    }
}

impl Default for BinanceHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl AggTradeSource for BinanceHttp {
    async fn fetch(
        &self,
        symbol: &str,
        from_id: Option<u64>,
        limit: u32,
    ) -> Result<Vec<AggTrade>, FeedError> {
        let limit = limit.min(MAX_PAGE_LIMIT);
        let url = format!("{}{}/aggTrades", self.base_url, self.market.rest_prefix());
        let mut query: Vec<(&str, String)> = vec![
            ("symbol", self.market.wire_symbol(symbol)),
            ("limit", limit.to_string()),
        ];
        if let Some(f) = from_id {
            query.push(("fromId", f.to_string()));
        }
        debug!(target: "quantick::feed", symbol, ?from_id, limit, "fetching aggTrades page");

        let resp = self
            .client
            .get(&url)
            .query(&query)
            .send()
            .await
            .map_err(|e| FeedError::Http(e.to_string()))?;
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| FeedError::Http(e.to_string()))?;
        if !status.is_success() {
            warn!(target: "quantick::feed", %status, symbol, "aggTrades request returned non-success");
            let code = || {
                serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|error| error.get("code").and_then(serde_json::Value::as_i64))
            };
            if self
                .market
                .history_expired_code()
                .is_some_and(|expired| code() == Some(expired))
            {
                return Err(FeedError::HistoryExpired);
            }
            return Err(FeedError::Http(format!("HTTP {status}: {body}")));
        }
        wire::parse_rest(&body).map_err(|e| FeedError::Decode(e.to_string()))
    }
}

/// Factual trades plus the venue's bounded-history outcome. A successful
/// partial response retains every fetched page even when older IDs expired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackfillBatch {
    /// Executions in ascending aggregate-ID order, without duplicates.
    pub trades: Vec<Trade>,
    /// The returned history reaches the USD-M 48-hour retention boundary.
    /// False when count trimming leaves older retained executions to load.
    pub retention_limited: bool,
}

/// Compatibility entry point returning only the fetched executions.
/// Use [`backfill_with_boundary`] when presenting history coverage.
///
/// # Errors
/// Returns transport, decoding or mapping failures.
pub async fn backfill<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    target: usize,
) -> Result<Vec<Trade>, FeedError> {
    Ok(backfill_with_boundary(source, symbol, target).await?.trades)
}

/// Compatibility entry point returning executions older than `before_id`.
/// Use [`backfill_before_with_boundary`] when presenting history coverage.
///
/// # Errors
/// Returns transport, decoding or mapping failures.
pub async fn backfill_before<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    before_id: u64,
    count: usize,
) -> Result<Vec<Trade>, FeedError> {
    Ok(
        backfill_before_with_boundary(source, symbol, before_id, count)
            .await?
            .trades,
    )
}

/// Recover the retained suffix of an expired page. Probes stay in the known
/// page's ID interval (at most ten binary probes for a 1000-ID page). Every
/// unrelated failure propagates; it is never labelled as a retention limit.
async fn older_page<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    from: u64,
    before: u64,
) -> Result<(Vec<AggTrade>, bool), FeedError> {
    match source.fetch(symbol, Some(from), MAX_PAGE_LIMIT).await {
        Ok(page) => return Ok((page, false)),
        Err(FeedError::HistoryExpired) => {}
        Err(error) => return Err(error),
    }
    let mut invalid = from;
    let mut valid = before.saturating_sub(1);
    if valid <= invalid {
        return Ok((Vec::new(), true));
    }
    let mut retained = match source.fetch(symbol, Some(valid), MAX_PAGE_LIMIT).await {
        Ok(page) => page,
        Err(FeedError::HistoryExpired) => return Ok((Vec::new(), true)),
        Err(error) => return Err(error),
    };
    while valid - invalid > 1 {
        let middle = invalid + (valid - invalid) / 2;
        match source.fetch(symbol, Some(middle), MAX_PAGE_LIMIT).await {
            Ok(page) => {
                valid = middle;
                retained = page;
            }
            Err(FeedError::HistoryExpired) => invalid = middle,
            Err(error) => return Err(error),
        }
    }
    Ok((retained, true))
}

/// Backfill the most recent `target` trades for `symbol`, ascending by agg_id.
///
/// Pages backward from the newest batch, deduping by `agg_id` (a [`BTreeMap`]
/// keeps the merge ordered and deterministic), until `target` trades are
/// collected or the earliest available trade is reached. Returns fewer than
/// `target` if the symbol has less history.
///
/// # Errors
///
/// Returns [`FeedError`] on any fetch/decode/map failure. Mapping fails fast: a
/// malformed price is surfaced, never silently dropped (data-honesty rule).
#[instrument(target = "quantick::feed", skip(source), fields(pages = tracing::field::Empty))]
pub async fn backfill_with_boundary<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    target: usize,
) -> Result<BackfillBatch, FeedError> {
    let mut collected: BTreeMap<u64, AggTrade> = BTreeMap::new();
    let mut pages = 0u32;
    let mut retention_limited = false;

    // Newest batch first (no from_id => most recent trades).
    let newest = source.fetch(symbol, None, MAX_PAGE_LIMIT).await?;
    pages += 1;
    for t in newest {
        collected.insert(t.agg_id, t);
    }

    // Page backward until we have enough or run out of history.
    while collected.len() < target {
        let Some(&earliest) = collected.keys().next() else {
            break; // nothing at all was returned
        };
        if earliest == 0 {
            break; // reached the very first trade
        }
        let from = earliest.saturating_sub(u64::from(MAX_PAGE_LIMIT));
        let (batch, limited) = older_page(source, symbol, from, earliest).await?;
        retention_limited |= limited;
        pages += 1;
        let before = collected.len();
        for t in batch {
            collected.entry(t.agg_id).or_insert(t);
        }
        if retention_limited || collected.len() == before {
            debug!(target: "quantick::feed", "no new trades from page; stopping backfill");
            break; // no progress; avoid looping forever
        }
    }

    // Keep the most recent `target`, ascending, and map to engine trades.
    let all: Vec<&AggTrade> = collected.values().collect();
    let start = all.len().saturating_sub(target);
    let trades = all[start..]
        .iter()
        .map(|a| a.to_trade())
        .collect::<Result<Vec<Trade>, _>>()?;

    tracing::Span::current().record("pages", pages);
    info!(
        target: "quantick::feed",
        symbol,
        target,
        fetched = trades.len(),
        pages,
        "backfill complete"
    );
    Ok(BackfillBatch {
        trades,
        retention_limited: retention_limited && start == 0,
    })
}

/// Backfill up to `count` trades *older than* `before_id`, ascending by agg_id.
///
/// Pages backward from `before_id` (exclusive) until `count` older trades are
/// collected or the earliest trade is reached. Returns the trades closest to
/// `before_id` so they sit contiguously in front of the history already loaded;
/// returns fewer than `count` (or empty) when there is not that much older
/// history. Deduping through a [`BTreeMap`] keeps the merge ordered and
/// deterministic.
///
/// # Errors
///
/// Returns [`FeedError`] on any fetch/decode/map failure. Mapping fails fast: a
/// malformed price is surfaced, never silently dropped (data-honesty rule).
#[instrument(target = "quantick::feed", skip(source), fields(pages = tracing::field::Empty))]
pub async fn backfill_before_with_boundary<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    before_id: u64,
    count: usize,
) -> Result<BackfillBatch, FeedError> {
    if before_id == 0 || count == 0 {
        return Ok(BackfillBatch {
            trades: Vec::new(),
            retention_limited: false,
        }); // nothing older exists, or nothing requested
    }
    let mut collected: BTreeMap<u64, AggTrade> = BTreeMap::new();
    let mut pages = 0u32;
    let mut retention_limited = false;
    // Exclusive upper bound of the region still to fetch.
    let mut cursor = before_id;

    while collected.len() < count && cursor > 0 {
        let from = cursor.saturating_sub(u64::from(MAX_PAGE_LIMIT));
        let (batch, limited) = older_page(source, symbol, from, cursor).await?;
        retention_limited |= limited;
        pages += 1;
        let before = collected.len();
        for t in batch {
            if t.agg_id < before_id {
                collected.entry(t.agg_id).or_insert(t);
            }
        }
        if retention_limited || from == 0 {
            break; // reached the very first trade
        }
        if collected.len() == before {
            debug!(target: "quantick::feed", "no new older trades from page; stopping");
            break; // no progress; avoid looping forever
        }
        cursor = from;
    }

    // Keep the `count` closest to `before_id` (the most recent of the older
    // trades), ascending, and map to engine trades.
    let all: Vec<&AggTrade> = collected.values().collect();
    let start = all.len().saturating_sub(count);
    let trades = all[start..]
        .iter()
        .map(|a| a.to_trade())
        .collect::<Result<Vec<Trade>, _>>()?;

    tracing::Span::current().record("pages", pages);
    info!(
        target: "quantick::feed",
        symbol,
        before_id,
        count,
        fetched = trades.len(),
        pages,
        "older backfill complete"
    );
    Ok(BackfillBatch {
        trades,
        retention_limited: retention_limited && start == 0,
    })
}

#[cfg(test)]
#[path = "backfill_tests.rs"]
mod backfill_tests;
