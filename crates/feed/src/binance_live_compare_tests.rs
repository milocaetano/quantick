//! Both sides at once on the public venue, no account. Manual:
//!
//! ```text
//! cargo build --release --manifest-path plugins/binance/Cargo.toml
//! BN_PLUGIN_DIR=$PWD/plugins/binance/target/release \
//!   cargo test --release -p quantick-feed --lib -- --ignored --nocapture binance_both_sides
//! ```
//!
//! `BN_SECONDS` (default 660) and `BN_SYMBOLS` size it; `BN_ONLY=built-in` runs
//! the built-in feeds alone, to read what they cost without the plugin.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use quantick_engine::Trade;
use rust_decimal::Decimal;

use super::*;
use crate::FeedHandle;

type PrintKey = (i64, Decimal, Decimal, bool);
type Levels = Vec<(Decimal, Decimal)>;
type Best = (Option<(Decimal, Decimal)>, Option<(Decimal, Decimal)>);
/// Levels a side compared: the two snapshots are taken at different moments,
/// so the far edge of each book differs by construction.
const COMPARED_LEVELS: usize = 100;

/// What one side showed, stamped with this machine's clock on arrival.
#[derive(Default)]
struct Seen {
    opening: usize,
    prints: Vec<PrintKey>,
    /// Arrival minus the venue's stamp, live prints and book images.
    trade_delay_ms: Vec<i64>,
    book_delay_ms: Vec<i64>,
    /// The book after each event, by venue time: its best levels, and a hash
    /// of the compared ones, so the harness holds little of what it measures.
    books: BTreeMap<i64, (Best, u64)>,
    held: (BTreeMap<Decimal, Decimal>, BTreeMap<Decimal, Decimal>),
    gaps: usize,
    notices: Vec<String>,
    candles: Vec<String>,
    day: Option<String>,
    decimals: Option<String>,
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
            // The built-in feed's opening hole, and its live prints.
            FeedEvent::Refilled(trades) => {
                self.opening += trades.len();
                self.prints.extend(trades.iter().map(key));
            }
            FeedEvent::Live(trade) => {
                self.trade_delay_ms.push(now - trade.timestamp_ms);
                self.prints.push(key(&trade));
            }
            FeedEvent::PriceDecimals(decimals) => self.decimals = Some(format!("{decimals:?}")),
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
        let top =
            |(price, quantity): (&Decimal, &Decimal)| (price.normalize(), quantity.normalize());
        let bids: Levels = (self.held.0.iter().rev().take(COMPARED_LEVELS).map(top)).collect();
        let asks: Levels = (self.held.1.iter().take(COMPARED_LEVELS).map(top)).collect();
        self.books.insert(time, {
            let mut hasher = DefaultHasher::new();
            (&bids, &asks).hash(&mut hasher);
            (
                (bids.first().copied(), asks.first().copied()),
                hasher.finish(),
            )
        });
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
    let best = |books: &BTreeMap<i64, (Best, u64)>, time| books.get(&time).map(|(b, _)| *b);
    let differing_best = shared
        .iter()
        .filter(|&&&time| best(&old.books, time) != best(&new.books, time))
        .count();
    let mut minutes: BTreeMap<i64, usize> = BTreeMap::new();
    for print in old.prints.iter().filter(|p| p.0 >= from && p.0 <= to) {
        *minutes.entry(print.0 / 60_000).or_insert(0) += 1;
    }
    println!("== {coin}");
    println!(
        "busiest minute: {} prints; best bid/ask differing at {differing_best} instants",
        minutes.values().max().copied().unwrap_or(0)
    );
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
    println!("price decimals equal: {}", old.decimals == new.decimals);
    println!("day open equal: {} ({:?})", old.day == new.day, new.day);
    println!("trade delay built-in: {}", percentiles(old.trade_delay_ms));
    println!("trade delay plugin:   {}", percentiles(new.trade_delay_ms));
    println!("book delay built-in:  {}", percentiles(old.book_delay_ms));
    println!("book delay plugin:    {}", percentiles(new.book_delay_ms));
    println!("notices built-in: {:?}", old.notices);
    println!("notices plugin:   {:?}", new.notices);
}

fn built_in_side(symbol: &str) -> FeedHandle {
    let market = if symbol.ends_with(".p") {
        BinanceMarket::UsdM
    } else {
        BinanceMarket::Spot
    };
    spawn_market(symbol, market)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "connects to the public Binance venue and needs the built plugin"]
async fn binance_both_sides_at_once() {
    // The host says here when a tab's channel was full.
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(std::io::stdout)
        .try_init();
    let var = |name: &str| std::env::var(name).ok();
    let dir = var("BN_PLUGIN_DIR").expect("the folder of the built plugin");
    let seconds = var("BN_SECONDS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(660);
    let symbols =
        var("BN_SYMBOLS").unwrap_or_else(|| "BTCUSDT,BTCUSDT.p,DODOUSDT,PAYPUSDT.p".to_owned());
    let alone = var("BN_ONLY").is_some_and(|only| only == "built-in");
    let manifest: PluginManifest = serde_json::from_str(&golden("manifest.json")).unwrap();
    let hub = match alone {
        true => None,
        false => Some(
            PluginSessionHub::spawn_process(&manifest, std::path::Path::new(&dir))
                .await
                .expect("the plugin starts"),
        ),
    };
    let runs: Vec<_> = symbols
        .split(',')
        .map(|symbol| {
            let old = tokio::spawn(watch_side(built_in_side(symbol), seconds));
            let new = hub.as_ref().map(|hub| {
                let plugin = crate::plugin::spawn_with_hub(symbol, hub);
                tokio::spawn(watch_side(plugin, seconds))
            });
            (symbol.to_owned(), old, new)
        })
        .collect();
    for (symbol, old, new) in runs {
        let old = old.await.unwrap();
        let new = match new {
            Some(new) => new.await.unwrap(),
            None => Seen::default(),
        };
        report(&symbol, old, new);
    }
}
