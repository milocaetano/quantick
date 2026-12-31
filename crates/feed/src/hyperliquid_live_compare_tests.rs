//! Both sides at once on the public venue, no account. Manual:
//!
//! ```text
//! cargo build --release --manifest-path plugins/hyperliquid/Cargo.toml
//! HL_PLUGIN_DIR=$PWD/plugins/hyperliquid/target/release \
//!   cargo test --release -p quantick-feed --lib -- --ignored --nocapture both_sides
//! ```
//!
//! `HL_SECONDS` (default 660) and `HL_COINS` (default `BTC,PURR`) size it.

use std::collections::BTreeMap;

use quantick_engine::Trade;
use rust_decimal::Decimal;

use super::*;
use crate::FeedHandle;

type PrintKey = (i64, Decimal, Decimal, bool);
type Levels = Vec<(Decimal, Decimal)>;

/// What one side showed, stamped with this machine's clock on arrival.
#[derive(Default)]
struct Seen {
    opening: usize,
    prints: Vec<PrintKey>,
    /// Arrival minus the venue's stamp, live prints and book images.
    trade_delay_ms: Vec<i64>,
    book_delay_ms: Vec<i64>,
    /// The whole book after each event, by venue time.
    books: BTreeMap<i64, (Levels, Levels)>,
    held: (BTreeMap<Decimal, Decimal>, BTreeMap<Decimal, Decimal>),
    gaps: usize,
    notices: Vec<String>,
    candles: Vec<String>,
    day: Option<String>,
}

fn key(trade: &Trade) -> PrintKey {
    let buy = trade.side == quantick_engine::Side::Buy;
    (trade.timestamp_ms, trade.price, trade.quantity, buy)
}

impl Seen {
    fn event(&mut self, event: FeedEvent) {
        let now = crate::clock::wall_clock_ms();
        match event {
            FeedEvent::Backfilled(trades) => {
                self.opening += trades.len();
                self.prints.extend(trades.iter().map(key));
            }
            FeedEvent::LiveBatch(trades) => {
                let delays = trades.iter().map(|t| now - t.timestamp_ms);
                self.trade_delay_ms.extend(delays);
                self.prints.extend(trades.iter().map(key));
            }
            FeedEvent::Continuity(_) => self.gaps += 1,
            FeedEvent::DayReference(day) => self.day = Some(format!("{day:?}")),
            FeedEvent::OhlcvHistory { bars, .. } => {
                self.candles
                    .extend(bars.iter().map(|bar| format!("{bar:?}")));
            }
            other => self.notices.push(format!("unexpected {}", row(&other))),
        }
    }

    fn book(&mut self, event: DepthEvent) {
        let now = crate::clock::wall_clock_ms();
        let (time, bids, asks, whole) = match &event {
            DepthEvent::Snapshot {
                effective_at_ms,
                snapshot,
                ..
            } => (*effective_at_ms, snapshot.bids(), snapshot.asks(), true),
            DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            } => (*event_time_ms, delta.bids(), delta.asks(), false),
            DepthEvent::Status { status, .. } => {
                self.notices.push(format!("book {status:?}"));
                return;
            }
        };
        self.book_delay_ms.push(now - time);
        if whole {
            self.held = Default::default();
        }
        for (side, levels) in [(&mut self.held.0, bids), (&mut self.held.1, asks)] {
            for level in levels {
                if level.quantity().is_zero() {
                    side.remove(&level.price());
                } else {
                    side.insert(level.price(), level.quantity());
                }
            }
        }
        let rows = |side: &BTreeMap<Decimal, Decimal>| -> Levels {
            side.iter()
                .map(|(p, q)| (p.normalize(), q.normalize()))
                .collect()
        };
        self.books
            .insert(time, (rows(&self.held.0), rows(&self.held.1)));
    }
}

async fn watch_side(mut feed: FeedHandle, seconds: u64) -> Seen {
    let now = crate::clock::wall_clock_ms();
    for command in [
        FeedCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        },
        FeedCommand::FetchOhlcv {
            interval_ms: ONE_MINUTE_MS,
            span_ms: 60 * ONE_MINUTE_MS,
            slice_ms: None,
            // A settled hour, so both sides read the same finished candles.
            before_ms: Some(now - now % ONE_MINUTE_MS - 2 * ONE_MINUTE_MS),
        },
    ] {
        assert!(feed.commands.send(command).await.is_ok(), "the feed runs");
    }
    let mut seen = Seen::default();
    let end = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(end);
    loop {
        tokio::select! {
            () = &mut end => return seen,
            Some(event) = feed.events.recv() => seen.event(event),
            Some(event) = feed.book_events.recv() => seen.book(event),
            Some(notice) = feed.notices.recv() => seen.notices.push(format!("{notice:?}")),
        }
    }
}

fn percentiles(mut delays: Vec<i64>) -> String {
    delays.sort_unstable();
    let at = |percent: usize| delays.get(delays.len().saturating_sub(1) * percent / 100);
    format!("n={} median={:?} p99={:?}", delays.len(), at(50), at(99))
}

/// Prints of `side` stamped within `[from, to]`, counted.
fn counted(side: &Seen, from: i64, to: i64) -> BTreeMap<PrintKey, i64> {
    let mut counts = BTreeMap::new();
    for print in side.prints.iter().filter(|p| p.0 >= from && p.0 <= to) {
        *counts.entry(*print).or_insert(0) += 1;
    }
    counts
}

fn report(coin: &str, old: Seen, new: Seen) {
    // Where both tapes were open: after the later opening window began, and
    // short of the end, where one side may not have been handed the last print.
    let start = |s: &Seen| s.prints.first().map_or(i64::MAX, |p| p.0);
    let stop = |s: &Seen| s.prints.last().map_or(i64::MIN, |p| p.0);
    let from = start(&old).max(start(&new));
    let to = stop(&old).min(stop(&new)) - 3_000;
    let (a, b) = (counted(&old, from, to), counted(&new, from, to));
    let missing = |from: &BTreeMap<PrintKey, i64>, other: &BTreeMap<PrintKey, i64>| -> i64 {
        from.iter()
            .map(|(k, n)| (n - other.get(k).unwrap_or(&0)).max(0))
            .sum()
    };
    let shared: Vec<_> = old
        .books
        .keys()
        .filter(|&time| new.books.contains_key(time))
        .collect();
    let differing = shared
        .iter()
        .filter(|&&time| old.books.get(time) != new.books.get(time))
        .count();
    println!("== {coin}");
    println!(
        "prints in the shared window: built-in {} plugin {} only-built-in {} only-plugin {}",
        a.values().sum::<i64>(),
        b.values().sum::<i64>(),
        missing(&a, &b),
        missing(&b, &a),
    );
    let volume = |side: &BTreeMap<PrintKey, i64>| -> Decimal {
        side.iter()
            .map(|(print, count)| print.2 * Decimal::from(*count))
            .sum()
    };
    println!(
        "volume in the shared window: built-in {} plugin {} over {} s",
        volume(&a),
        volume(&b),
        (to - from) / 1_000,
    );
    println!(
        "opening window: built-in {} plugin {}",
        old.opening, new.opening
    );
    println!("gap marks: built-in {} plugin {}", old.gaps, new.gaps);
    println!(
        "books: built-in {} plugin {} shared instants {} differing {}",
        old.books.len(),
        new.books.len(),
        shared.len(),
        differing
    );
    println!(
        "candles: built-in {} plugin {} equal {}",
        old.candles.len(),
        new.candles.len(),
        old.candles == new.candles
    );
    println!("day open equal: {} ({:?})", old.day == new.day, new.day);
    println!("trade delay built-in: {}", percentiles(old.trade_delay_ms));
    println!("trade delay plugin:   {}", percentiles(new.trade_delay_ms));
    println!("book delay built-in:  {}", percentiles(old.book_delay_ms));
    println!("book delay plugin:    {}", percentiles(new.book_delay_ms));
    println!("notices built-in: {:?}", old.notices);
    println!("notices plugin:   {:?}", new.notices);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "connects to Hyperliquid mainnet and needs the built plugin"]
async fn both_sides_at_once() {
    let dir = std::env::var("HL_PLUGIN_DIR").expect("the folder of the built plugin");
    let seconds = std::env::var("HL_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(660);
    let coins = std::env::var("HL_COINS").unwrap_or_else(|_| "BTC,PURR".to_owned());
    let manifest: PluginManifest = serde_json::from_str(&golden("manifest.json")).unwrap();
    let hub = PluginSessionHub::spawn_process(&manifest, std::path::Path::new(&dir))
        .await
        .expect("the plugin starts");
    let runs: Vec<_> = coins
        .split(',')
        .map(|coin| {
            let old = tokio::spawn(watch_side(spawn(coin), seconds));
            let plugin = crate::plugin::spawn_with_hub(coin, &hub);
            let new = tokio::spawn(watch_side(plugin, seconds));
            (coin.to_owned(), old, new)
        })
        .collect();
    for (coin, old, new) in runs {
        report(&coin, old.await.unwrap(), new.await.unwrap());
    }
}
