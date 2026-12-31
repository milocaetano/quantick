//! The venue's public market list, spot and USD-M perpetuals, as
//! `list_symbols` answers it. No account and no key.

use std::str::FromStr as _;
use std::time::Duration;

use quantick_plugin_protocol::{Decimal, PluginSymbolInfoWire};
use serde::Deserialize;

use crate::market::BinanceMarket;
use crate::quiet;

/// The whole list is several megabytes.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct Listing {
    symbols: Vec<Listed>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    symbol: String,
    status: String,
    base_asset: String,
    quote_asset: String,
    #[serde(default)]
    contract_type: Option<String>,
    #[serde(default)]
    filters: Vec<Filter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Filter {
    filter_type: String,
    #[serde(default)]
    tick_size: Option<String>,
}

/// The markets of one `exchangeInfo` body that trade now, named as quantick
/// names them: a perpetual ends in `.p`. Dated futures are left out.
///
/// # Errors
/// The body is not an `exchangeInfo`.
pub fn parse(
    market: BinanceMarket,
    body: &str,
) -> Result<Vec<PluginSymbolInfoWire>, serde_json::Error> {
    let listing: Listing = serde_json::from_str(body)?;
    let perpetual = market == BinanceMarket::UsdM;
    let kind = if perpetual { "perpetual" } else { "spot" };
    Ok(listing
        .symbols
        .into_iter()
        .filter(|one| one.status == "TRADING")
        .filter(|one| !perpetual || one.contract_type.as_deref() == Some("PERPETUAL"))
        .map(|one| {
            let tick = (one.filters.iter())
                .find(|filter| filter.filter_type == "PRICE_FILTER")
                .and_then(|filter| filter.tick_size.as_deref())
                .and_then(|text| Decimal::from_str(text).ok())
                .filter(|tick| *tick > Decimal::ZERO)
                .map(|tick| tick.normalize());
            PluginSymbolInfoWire {
                description: Some(format!("{} / {} {kind}", one.base_asset, one.quote_asset)),
                symbol: market.display_symbol(&one.symbol),
                exchange: None,
                tick_size: tick,
            }
        })
        .collect())
}

/// Dollar pairs first, so they head an answer.
fn quote_rank(one: &PluginSymbolInfoWire) -> u8 {
    let described = one.description.as_deref().unwrap_or_default();
    ["/ USDT ", "/ USDC "]
        .iter()
        .position(|quote| described.contains(quote))
        .map_or(2, |place| u8::from(place > 0))
}

async fn fetch(
    client: &reqwest::Client,
    market: BinanceMarket,
    base_url: &str,
) -> Result<Vec<PluginSymbolInfoWire>, String> {
    if quiet::may_ask(base_url).is_err() {
        return Err("the exchange asked for silence, try again later".to_owned());
    }
    let url = format!("{base_url}{}/exchangeInfo", market.rest_prefix());
    let sent = client.get(url).timeout(LIST_TIMEOUT).send().await;
    let response = sent.map_err(|error| error.to_string())?;
    // The status below reports a refusal; this keeps the silence it asks for.
    quiet::heed(base_url, &response).ok();
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let body = response.text().await.map_err(|error| error.to_string())?;
    parse(market, &body).map_err(|error| error.to_string())
}

/// Both markets' lists, dollar pairs first, spot before perpetual.
///
/// # Errors
/// Either list could not be read: half a list would read as the whole.
pub async fn listing(spot: &str, futures: &str) -> Result<Vec<PluginSymbolInfoWire>, String> {
    let client = reqwest::Client::new();
    let (spot, futures) = tokio::join!(
        fetch(&client, BinanceMarket::Spot, spot),
        fetch(&client, BinanceMarket::UsdM, futures),
    );
    let mut all = spot?;
    all.extend(futures?);
    all.sort_by_key(quote_rank);
    Ok(all)
}

#[cfg(test)]
#[path = "symbols_tests.rs"]
mod symbols_tests;
