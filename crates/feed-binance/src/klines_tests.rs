use super::*;
use crate::backfill::MAX_RETRY_WAIT;
use std::cell::RefCell;

#[test]
fn every_interval_binance_serves_maps_to_its_kline_name() {
    let minute = ONE_MINUTE_MS;
    let hour = 60 * minute;
    let day = quantick_engine::time_bucket::DAY_MS;
    assert_eq!(kline_interval_for(minute), Some("1m"));
    assert_eq!(kline_interval_for(15 * minute), Some("15m"));
    assert_eq!(kline_interval_for(6 * hour), Some("6h"));
    assert_eq!(kline_interval_for(day), Some("1d"));
    assert_eq!(kline_interval_for(3 * day), Some("3d"));
    assert_eq!(
        kline_interval_for(quantick_engine::time_bucket::WEEK_MS),
        Some("1w")
    );
    assert_eq!(
        kline_interval_for(quantick_engine::time_bucket::CALENDAR_MONTH_MS),
        Some("1M")
    );
    assert_eq!(KLINE_INTERVALS.len(), 15);
    assert_eq!(kline_interval_for(10 * minute), None);
    assert_eq!(kline_interval_for(90_000), None);
}

/// One verbatim row from Binance's `klines` documentation, retyped for a
/// one-minute BTCUSDT bucket. The mixed types are the point: two integers,
/// a trade count, and eight decimal strings, in a fixed order.
const PAGE: &str = r#"[
      [1499040000000,"0.01634790","0.80000000","0.01575800","0.01577100","148976.11427815",
       1499040059999,"2434.19055334",308,"1756.87402397","28.46694368","0"]
    ]"#;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).unwrap()
}

#[test]
fn a_documented_row_maps_with_the_venues_own_aggressor_split() {
    let klines = parse_klines(PAGE).expect("the documented shape parses");
    assert_eq!(klines.len(), 1);
    let bar = klines[0].to_bar(ONE_MINUTE_MS).expect("maps");

    assert_eq!(bar.open_time, 1_499_040_000_000);
    // The bucket rule this crate applies agrees with Binance's own close
    // time, which is what lets every provider carry the same rule.
    assert_eq!(bar.close_time, klines[0].close_time);
    assert_eq!(bar.close_time, bar.open_time + ONE_MINUTE_MS - 1);

    assert_eq!(bar.open, dec("0.01634790"));
    assert_eq!(bar.high, dec("0.80000000"));
    assert_eq!(bar.low, dec("0.01575800"));
    assert_eq!(bar.close, dec("0.01577100"));
    assert_eq!(bar.trade_count, 308);

    // Field 9 is the taker-buy base volume: buys are the venue's number,
    // sells are the remainder, and both are exact.
    assert_eq!(bar.buy_volume, dec("1756.87402397"));
    assert_eq!(
        bar.sell_volume,
        dec("148976.11427815") - dec("1756.87402397")
    );
    assert_eq!(bar.volume(), dec("148976.11427815"));
    assert!(
        bar.delta() < Decimal::ZERO,
        "sellers dominated this bucket, and here that is a measurement"
    );
}

#[test]
fn an_empty_or_incoherent_bucket_is_dropped() {
    let zero_volume = Kline {
        open_time: 0,
        close_time: 59_999,
        open: "10".into(),
        high: "10".into(),
        low: "10".into(),
        close: "10".into(),
        volume: "0".into(),
        taker_buy_volume: "0".into(),
        trades: 0,
    };
    assert!(zero_volume.to_bar(ONE_MINUTE_MS).is_none());

    // More bought by takers than traded at all: a negative sell volume.
    let over_bought = Kline {
        volume: "5".into(),
        taker_buy_volume: "6".into(),
        ..zero_volume.clone()
    };
    assert!(over_bought.to_bar(ONE_MINUTE_MS).is_none());

    // High below low.
    let inverted = Kline {
        volume: "5".into(),
        taker_buy_volume: "1".into(),
        high: "9".into(),
        low: "11".into(),
        ..zero_volume.clone()
    };
    assert!(inverted.to_bar(ONE_MINUTE_MS).is_none());

    // A price no instrument trades at.
    let free = Kline {
        volume: "5".into(),
        taker_buy_volume: "1".into(),
        open: "0".into(),
        ..zero_volume
    };
    assert!(free.to_bar(ONE_MINUTE_MS).is_none());
}

#[test]
fn a_short_row_is_skipped_and_the_page_survives() {
    // Forward compatibility in both directions: a row missing the fields
    // this reads is skipped, and a row with extra trailing ones is fine.
    let mixed = r#"[
          [1,"1","2","0.5","1.5","10",60000,"15",3,"4"],
          [2,"1","2"],
          [3,"1","2","0.5","1.5","10",120000,"15",3,"4","5","0","future-field"]
        ]"#;
    let klines = parse_klines(mixed).expect("parses");
    assert_eq!(klines.len(), 2, "only the truncated row is skipped");
    assert_eq!(klines[0].open_time, 1);
    assert_eq!(klines[1].open_time, 3);

    // A body that is not an array at all is a real error.
    assert!(matches!(
        parse_klines(r#"{"code":-1121,"msg":"Invalid symbol."}"#),
        Err(FeedError::Decode(_))
    ));
}

/// A scripted source: each `fetch` pops the next queued outcome.
struct ScriptedSource {
    pages: RefCell<Vec<Result<Vec<Kline>, FeedError>>>,
    calls: RefCell<Vec<i64>>,
}

impl ScriptedSource {
    fn new(pages: Vec<Result<Vec<Kline>, FeedError>>) -> Self {
        Self {
            pages: RefCell::new(pages),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl KlineSource for ScriptedSource {
    async fn fetch(
        &self,
        _symbol: &str,
        _interval: &str,
        start_ms: i64,
        _end_ms: i64,
        _limit: u32,
    ) -> Result<Vec<Kline>, FeedError> {
        self.calls.borrow_mut().push(start_ms);
        let mut pages = self.pages.borrow_mut();
        if pages.is_empty() {
            return Ok(Vec::new());
        }
        pages.remove(0)
    }
}

/// A coherent one-minute candle: `close` must sit inside the 9..12 range
/// the helper fixes, or the mapper rightly refuses the row.
fn kline(open_time: i64, close: &str) -> Kline {
    Kline {
        open_time,
        close_time: open_time + ONE_MINUTE_MS - 1,
        open: "10".into(),
        high: "12".into(),
        low: "9".into(),
        close: close.into(),
        volume: "10".into(),
        taker_buy_volume: "4".into(),
        trades: 7,
    }
}

#[tokio::test]
async fn paging_walks_forward_and_merges_overlaps_deterministically() {
    // Pages overlap at their seam, which is ordinary: the second page
    // starts at the bucket after the newest one seen, and a venue may
    // repeat it. The later value wins and the series stays ascending.
    let source = ScriptedSource::new(vec![
        Ok(vec![kline(0, "9.5"), kline(ONE_MINUTE_MS, "10.5")]),
        Ok(vec![
            kline(ONE_MINUTE_MS, "11.5"),
            kline(2 * ONE_MINUTE_MS, "10.75"),
        ]),
        Ok(Vec::new()),
    ]);
    let history = fetch_history(
        &source,
        "BTCUSDT",
        KLINE_INTERVAL_1M,
        ONE_MINUTE_MS,
        0,
        10 * ONE_MINUTE_MS,
    )
    .await;

    assert!(history.complete);
    assert_eq!(history.bars.len(), 3, "the repeated bucket merged");
    assert_eq!(
        history.bars.iter().map(|b| b.open_time).collect::<Vec<_>>(),
        [0, ONE_MINUTE_MS, 2 * ONE_MINUTE_MS]
    );
    assert_eq!(
        history.bars[1].close,
        dec("11.5"),
        "a repeated bucket is a correction: the later value wins"
    );
}

#[tokio::test]
async fn a_venue_that_keeps_refusing_yields_a_labelled_partial() {
    // The case that decides between "six weeks, and we say so" and "an
    // empty chart because week seven timed out".
    let source = ScriptedSource::new(vec![
        Ok(vec![kline(0, "10.5")]),
        Err(FeedError::RateLimited {
            retry_after: Some(Duration::from_secs(0)),
        }),
        Err(FeedError::RateLimited {
            retry_after: Some(Duration::from_secs(0)),
        }),
        Err(FeedError::RateLimited {
            retry_after: Some(Duration::from_secs(0)),
        }),
        Err(FeedError::RateLimited {
            retry_after: Some(Duration::from_secs(0)),
        }),
    ]);
    let history = fetch_history(
        &source,
        "BTCUSDT",
        KLINE_INTERVAL_1M,
        ONE_MINUTE_MS,
        0,
        100 * ONE_MINUTE_MS,
    )
    .await;

    assert!(!history.complete, "the shortfall is labelled, not hidden");
    assert_eq!(history.bars.len(), 1, "what was collected is kept");
    // One initial attempt plus MAX_PAGE_RETRIES on the failing page.
    assert_eq!(
        source.calls.borrow().len(),
        1 + 1 + MAX_PAGE_RETRIES as usize
    );
}

#[tokio::test]
async fn a_ban_length_wait_is_refused_rather_than_slept_through() {
    let source = ScriptedSource::new(vec![Err(FeedError::RateLimited {
        retry_after: Some(MAX_RETRY_WAIT + Duration::from_secs(1)),
    })]);
    let history = fetch_history(
        &source,
        "BTCUSDT",
        KLINE_INTERVAL_1M,
        ONE_MINUTE_MS,
        0,
        10 * ONE_MINUTE_MS,
    )
    .await;

    assert!(!history.complete);
    assert!(history.bars.is_empty());
    assert_eq!(
        source.calls.borrow().len(),
        1,
        "a ban is not retried; it is reported"
    );
}

// Paused clock: the budget is 512 pages and each pays PAGE_DELAY, which is
// thirteen real seconds of nothing. The scripted source does no I/O, so
// auto-advancing the timer changes what is measured not at all.
#[tokio::test(start_paused = true)]
async fn the_page_budget_bounds_a_venue_that_answers_one_candle_at_a_time() {
    // A venue that advances by exactly one bucket per page would need
    // one request per bucket. The budget is what turns that from
    // an unbounded loop into a labelled partial.
    struct Dribble;
    impl KlineSource for Dribble {
        async fn fetch(
            &self,
            _symbol: &str,
            _interval: &str,
            start_ms: i64,
            _end_ms: i64,
            _limit: u32,
        ) -> Result<Vec<Kline>, FeedError> {
            Ok(vec![kline(start_ms, "10.5")])
        }
    }
    let history = fetch_history(
        &Dribble,
        "BTCUSDT",
        KLINE_INTERVAL_1M,
        ONE_MINUTE_MS,
        0,
        // A span far wider than the budget can walk one bucket at a time.
        ONE_MINUTE_MS * 100_000,
    )
    .await;
    assert!(!history.complete, "the shortfall is labelled, not hidden");
    assert_eq!(
        history.bars.len(),
        MAX_PAGES as usize,
        "one bar per page, and the budget is what stopped it"
    );
}

#[tokio::test]
async fn a_venue_stuck_on_one_bucket_cannot_loop_forever() {
    // A source that always answers with the same bucket would re-request
    // the same page indefinitely without the no-progress guard.
    let source = ScriptedSource::new(vec![
        Ok(vec![kline(0, "10.5")]),
        Ok(vec![kline(0, "10.5")]),
        Ok(vec![kline(0, "10.5")]),
    ]);
    let history = fetch_history(
        &source,
        "BTCUSDT",
        KLINE_INTERVAL_1M,
        // An interval of zero cannot advance the cursor.
        0,
        0,
        10 * ONE_MINUTE_MS,
    )
    .await;
    assert_eq!(
        source.calls.borrow().len(),
        1,
        "it stopped instead of spinning"
    );
    assert!(history.bars.len() <= 1);
}
