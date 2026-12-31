//! Exact instrument price steps from exchangeInfo, never display precision.

use quantick_plugin_protocol::Decimal;
use serde::Deserialize;
use std::str::FromStr as _;

#[derive(Deserialize)]
struct ExchangeInfo {
    symbols: Vec<Instrument>,
}

#[derive(Deserialize)]
struct Instrument {
    symbol: String,
    filters: Vec<Filter>,
}

#[derive(Deserialize)]
struct Filter {
    #[serde(rename = "filterType")]
    kind: String,
    #[serde(rename = "tickSize")]
    tick_size: Option<String>,
}

/// Why an exchangeInfo body yields no usable price step.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(super) enum PriceStepError {
    /// The body is not JSON of the expected shape, or the tick is not a number.
    #[error("{0}")]
    Malformed(String),
    /// The body lists no instrument of that symbol.
    #[error("exchangeInfo has no instrument {0}")]
    NoInstrument(String),
    /// The instrument carries no `PRICE_FILTER`.
    #[error("exchangeInfo has no PRICE_FILTER for {0}")]
    NoPriceFilter(String),
    /// The `PRICE_FILTER` has no `tickSize`.
    #[error("PRICE_FILTER has no tickSize")]
    NoTickSize,
    /// The `tickSize` is zero or negative; carries the text.
    #[error("PRICE_FILTER tickSize must be positive: {0}")]
    NotPositive(String),
}

pub(super) fn price_step(body: &str, symbol: &str) -> Result<Decimal, PriceStepError> {
    let info: ExchangeInfo =
        serde_json::from_str(body).map_err(|error| PriceStepError::Malformed(error.to_string()))?;
    let instrument = info
        .symbols
        .into_iter()
        .find(|entry| entry.symbol == symbol)
        .ok_or_else(|| PriceStepError::NoInstrument(symbol.to_owned()))?;
    let filter = instrument
        .filters
        .into_iter()
        .find(|filter| filter.kind == "PRICE_FILTER")
        .ok_or_else(|| PriceStepError::NoPriceFilter(symbol.to_owned()))?;
    let value = filter.tick_size.ok_or(PriceStepError::NoTickSize)?;
    let step =
        Decimal::from_str(&value).map_err(|error| PriceStepError::Malformed(error.to_string()))?;
    if step <= Decimal::ZERO {
        return Err(PriceStepError::NotPositive(value));
    }
    Ok(step)
}
#[cfg(test)]
#[path = "metadata_tests.rs"]
mod metadata_tests;
