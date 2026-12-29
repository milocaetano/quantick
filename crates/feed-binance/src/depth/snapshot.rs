//! REST order-book snapshot retrieval.
//!
//! The source is abstracted behind [`DepthSnapshotSource`] so synchronization
//! tests never need network access.

use tracing::{debug, warn};

use crate::backfill::FeedError;
use crate::quiet;

use super::wire::{DepthSnapshot, DepthWireError, parse_snapshot};

/// Binance's public REST base URL for current Spot depth.
pub const BINANCE_DEPTH_REST_BASE: &str = "https://api.binance.com";

/// How long one snapshot request may take before the depth socket gives up
/// on it; each depth (re)connect waits on one.
const SNAPSHOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Maximum number of levels Binance returns per side.
pub const MAX_DEPTH_LIMIT: u16 = 5_000;

/// Snapshot fetch/decode failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DepthSnapshotError {
    /// Transport failure.
    #[error("depth snapshot transport error: {0}")]
    Transport(String),
    /// Non-success HTTP response.
    #[error("depth snapshot HTTP {status}: {body}")]
    HttpStatus {
        /// Numeric HTTP status.
        status: u16,
        /// Response body, retained for diagnostics.
        body: String,
    },
    /// Successful response with an invalid depth payload.
    #[error("depth snapshot decode error: {0}")]
    Decode(DepthWireError),
    /// Invalid or absent instrument price-step metadata.
    #[error("depth metadata error: {0}")]
    Metadata(String),
}

/// A source of current Binance-style depth snapshots.
#[allow(async_fn_in_trait)]
pub trait DepthSnapshotSource {
    /// Optional exact venue price step, fetched once per socket generation.
    /// Sources without instrument metadata retain their existing behavior.
    ///
    /// # Errors
    /// Returns transport, HTTP-status or invalid metadata errors.
    async fn fetch_price_step(
        &self,
        _symbol: &str,
    ) -> Result<Option<rust_decimal::Decimal>, DepthSnapshotError> {
        Ok(None)
    }

    /// Fetch up to `limit` current levels per side for `symbol`.
    ///
    /// # Errors
    ///
    /// Returns a typed transport, HTTP-status or decode failure.
    async fn fetch_depth(
        &self,
        symbol: &str,
        limit: u16,
    ) -> Result<DepthSnapshot, DepthSnapshotError>;
}

/// Real public Binance REST snapshot source.
#[derive(Debug, Clone)]
pub struct BinanceDepthHttp {
    base_url: String,
    client: reqwest::Client,
    market: crate::BinanceMarket,
}

impl BinanceDepthHttp {
    /// Source pointing at the public Binance REST endpoint.
    #[must_use]
    pub fn new() -> Self {
        Self::with_base_url(BINANCE_DEPTH_REST_BASE)
    }

    /// Source pointing at a custom base URL.
    #[must_use]
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self::with_market_base(crate::BinanceMarket::Spot, base_url)
    }

    /// Public depth source for this market.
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

impl Default for BinanceDepthHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl DepthSnapshotSource for BinanceDepthHttp {
    async fn fetch_price_step(
        &self,
        symbol: &str,
    ) -> Result<Option<rust_decimal::Decimal>, DepthSnapshotError> {
        quiet::may_ask(&self.base_url)
            .map_err(|held| DepthSnapshotError::Transport(FeedError::from(held).to_string()))?;
        let wire_symbol = self.market.wire_symbol(symbol);
        let url = format!(
            "{}{}/exchangeInfo",
            self.base_url,
            self.market.rest_prefix()
        );
        let response = self
            .client
            .get(url)
            .query(&[("symbol", wire_symbol.as_str())])
            .timeout(SNAPSHOT_TIMEOUT)
            .send()
            .await
            .map_err(|error| DepthSnapshotError::Transport(error.to_string()))?;
        // The status below reports a refusal; this keeps the silence it asks for.
        quiet::heed(&self.base_url, &response).ok();
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|error| DepthSnapshotError::Transport(error.to_string()))?;
        if !status.is_success() {
            return Err(DepthSnapshotError::HttpStatus {
                status: status.as_u16(),
                body,
            });
        }
        super::metadata::price_step(&body, &wire_symbol)
            .map(Some)
            .map_err(|error| DepthSnapshotError::Metadata(error.to_string()))
    }

    async fn fetch_depth(
        &self,
        symbol: &str,
        limit: u16,
    ) -> Result<DepthSnapshot, DepthSnapshotError> {
        quiet::may_ask(&self.base_url)
            .map_err(|held| DepthSnapshotError::Transport(FeedError::from(held).to_string()))?;
        let limit = limit.clamp(1, self.market.max_depth());
        let url = format!("{}{}/depth", self.base_url, self.market.rest_prefix());
        let wire_symbol = self.market.wire_symbol(symbol);
        debug!(
            target: "quantick::depth",
            schema_version = 1_u8,
            event_code = "depth_snapshot_request",
            symbol,
            limit,
            action = "fetch",
            "fetching Binance depth snapshot"
        );
        let response = self
            .client
            .get(url)
            .query(&[
                ("symbol", wire_symbol.as_str()),
                ("limit", &limit.to_string()),
            ])
            .send()
            .await
            .map_err(|error| DepthSnapshotError::Transport(error.to_string()))?;
        // The status below reports a refusal; this keeps the silence it asks for.
        quiet::heed(&self.base_url, &response).ok();
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|error| DepthSnapshotError::Transport(error.to_string()))?;
        if !status.is_success() {
            warn!(
                target: "quantick::depth",
                schema_version = 1_u8,
                event_code = "depth_snapshot_http_error",
                symbol,
                status = status.as_u16(),
                action = "retry",
                "Binance depth snapshot returned non-success"
            );
            return Err(DepthSnapshotError::HttpStatus {
                status: status.as_u16(),
                body,
            });
        }
        parse_snapshot(&body).map_err(DepthSnapshotError::Decode)
    }
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod snapshot_tests;
