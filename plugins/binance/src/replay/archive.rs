//! data.binance.vision: which days it holds, and one file of it, checked
//! against its published checksum.

use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use futures_util::future::try_join_all;
use quantick_plugin_protocol::ReplayDay;

use super::Failure;
use crate::market::BinanceMarket;
use crate::quiet;

const FILES: &str = "https://data.binance.vision";
/// The bucket behind the site, which is what its own file browser lists.
const LISTING: &str = "https://s3-ap-northeast-1.amazonaws.com/data.binance.vision";
/// The year Binance opened.
const FIRST_YEAR: i64 = 2017;
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const SILENCE_LIMIT: Duration = Duration::from_secs(30);
/// Bytes between two signs of life while a file comes in.
const TICK_BYTES: u64 = 1 << 20;

/// A day's aggTrades, up to the day itself: what a file name starts with.
fn folder(market: BinanceMarket, symbol: &str) -> String {
    let market_path = match market {
        BinanceMarket::Spot => "spot",
        BinanceMarket::UsdM => "futures/um",
    };
    let symbol = market.wire_symbol(symbol);
    format!("data/{market_path}/daily/aggTrades/{symbol}/{symbol}-aggTrades-")
}

/// The days named by the zips of one listing page, each with its size.
fn listed(page: &str) -> Result<Vec<ReplayDay>, Failure> {
    // A year is under the page's 1,000 keys: more means half a year is here.
    if !page.contains("<IsTruncated>false</IsTruncated>") {
        return Err(Failure::Broken("the day list is not whole".to_owned()));
    }
    Ok(page
        .split("<Key>")
        .skip(1)
        .filter_map(|rest| {
            let (key, facts) = rest.split_once("</Key>")?;
            let name = key.strip_suffix(".zip")?;
            let size = facts.split_once("<Size>").map(|(_, size)| size);
            let size = size.and_then(|size| size.split_once("</Size>"));
            Some(ReplayDay {
                day: name.get(name.len().checked_sub(10)?..)?.to_owned(),
                detail: "trades".to_owned(),
                bytes: size.and_then(|(size, _)| size.parse().ok()),
            })
        })
        .collect())
}

fn unreachable_host(error: reqwest::Error) -> Failure {
    // The URL is long and names nothing the user can act on.
    let error = error.without_url();
    let mut text = error.to_string();
    if let Some(cause) = std::error::Error::source(&error) {
        text = format!("{text}, {cause}");
    }
    Failure::Unreachable(text)
}

pub(super) struct Archive {
    client: reqwest::Client,
}

impl Archive {
    pub(super) fn public() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "quantick-plugin-binance/",
                env!("CARGO_PKG_VERSION")
            ))
            .connect_timeout(CONNECT_LIMIT)
            .read_timeout(SILENCE_LIMIT)
            .build()
            .unwrap_or_default();
        Self { client }
    }

    /// `None` for a file that is not there.
    async fn get(
        &self,
        host: &str,
        request: reqwest::RequestBuilder,
    ) -> Result<Option<reqwest::Response>, Failure> {
        quiet::may_ask(host)?;
        let response = request.send().await.map_err(unreachable_host)?;
        quiet::heed(host, &response)?;
        match response.status().as_u16() {
            200 => Ok(Some(response)),
            404 => Ok(None),
            status => Err(Failure::Status(status)),
        }
    }

    async fn text(&self, host: &str, request: reqwest::RequestBuilder) -> Result<String, Failure> {
        let response = self.get(host, request).await?;
        let response = response.ok_or(Failure::Status(404))?;
        response.text().await.map_err(unreachable_host)
    }

    /// Every day of trades held for `symbol`, ascending. One request a year,
    /// together: paging through the whole list takes seven in a row.
    pub(super) async fn days(
        &self,
        market: BinanceMarket,
        symbol: &str,
        this_year: i64,
    ) -> Result<Vec<ReplayDay>, Failure> {
        let years = (FIRST_YEAR..=this_year).map(|year| async move {
            let prefix = format!("{}{year}-", folder(market, symbol));
            let query = [("delimiter", "/"), ("prefix", prefix.as_str())];
            let request = self.client.get(LISTING).query(&query);
            listed(&self.text(LISTING, request).await?)
        });
        Ok(try_join_all(years).await?.concat())
    }

    /// Writes one day's zip to `into`; `false` when the archive has none.
    pub(super) async fn fetch(
        &self,
        market: BinanceMarket,
        symbol: &str,
        day: &str,
        into: &Path,
        mut tick: impl FnMut(u64, Option<u64>),
    ) -> Result<bool, Failure> {
        let url = format!("{FILES}/{}{day}.zip", folder(market, symbol));
        let Some(mut response) = self.get(FILES, self.client.get(&url)).await? else {
            return Ok(false);
        };
        let checksum = self.client.get(format!("{url}.CHECKSUM"));
        let published = self.text(FILES, checksum).await?;
        let mut file = File::create(into)?;
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        let (mut unsaid, mut got, total) = (0, 0, response.content_length());
        while let Some(chunk) = response.chunk().await.map_err(unreachable_host)? {
            digest.update(&chunk);
            file.write_all(&chunk)?;
            unsaid += chunk.len() as u64;
            got += chunk.len() as u64;
            if unsaid >= TICK_BYTES {
                unsaid = 0;
                tick(got, total);
            }
        }
        check(digest.finish().as_ref(), &published)?;
        Ok(true)
    }
}

/// `published` is the `.CHECKSUM` file: the SHA-256 in hex, then the name.
pub(super) fn check(digest: &[u8], published: &str) -> Result<(), Failure> {
    let got: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let named = published.split_whitespace().next().unwrap_or_default();
    if got.eq_ignore_ascii_case(named) {
        Ok(())
    } else {
        Err(Failure::Checksum)
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod archive_tests;
