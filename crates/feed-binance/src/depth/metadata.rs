//! Exact instrument price steps from exchangeInfo, never display precision.

use rust_decimal::Decimal;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PriceStepError {
    /// The body is not JSON of the expected shape, or the tick is not a number.
    Malformed(String),
    /// The body lists no instrument of that symbol.
    NoInstrument(String),
    /// The instrument carries no `PRICE_FILTER`.
    NoPriceFilter(String),
    /// The `PRICE_FILTER` has no `tickSize`.
    NoTickSize,
    /// The `tickSize` is zero or negative; carries the text.
    NotPositive(String),
}

impl std::fmt::Display for PriceStepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(reason) => f.write_str(reason),
            Self::NoInstrument(symbol) => write!(f, "exchangeInfo has no instrument {symbol}"),
            Self::NoPriceFilter(symbol) => {
                write!(f, "exchangeInfo has no PRICE_FILTER for {symbol}")
            }
            Self::NoTickSize => f.write_str("PRICE_FILTER has no tickSize"),
            Self::NotPositive(value) => {
                write!(f, "PRICE_FILTER tickSize must be positive: {value}")
            }
        }
    }
}

impl std::error::Error for PriceStepError {}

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
mod tests {
    use super::*;

    #[test]
    fn filter_wins_over_precision_and_lot_size_for_the_exact_instrument() {
        let body = r#"{"symbols":[{"symbol":"ETHUSDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"1"}]},{"symbol":"BTCUSDT","pricePrecision":2,"filters":[{"filterType":"LOT_SIZE","stepSize":"0.001"},{"filterType":"PRICE_FILTER","tickSize":"0.10"}]}]}"#;
        assert_eq!(price_step(body, "BTCUSDT"), Ok(Decimal::new(1, 1)));
        assert!(price_step(body, "BTCUSDT.p").is_err());
    }

    #[test]
    fn absent_invalid_or_disabled_filters_are_errors_not_inferred_steps() {
        for filter in [
            r#"{"filterType":"LOT_SIZE"}"#,
            r#"{"filterType":"PRICE_FILTER"}"#,
            r#"{"filterType":"PRICE_FILTER","tickSize":"0"}"#,
            r#"{"filterType":"PRICE_FILTER","tickSize":"-1"}"#,
            r#"{"filterType":"PRICE_FILTER","tickSize":"bad"}"#,
        ] {
            let body = format!(r#"{{"symbols":[{{"symbol":"BTCUSDT","filters":[{filter}]}}]}}"#);
            assert!(price_step(&body, "BTCUSDT").is_err());
        }
    }
}
