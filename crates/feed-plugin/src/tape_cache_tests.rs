use quantick_engine::{Side, Trade};
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};
use rust_decimal::Decimal;

use super::{MAX_CACHED_PRINTS, TapeCache};

fn trade(ts: i64) -> Trade {
    Trade {
        agg_id: u64::try_from(ts).expect("positive"),
        timestamp_ms: ts,
        price: Decimal::from(130_000),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// `(backfilled timestamps, gaps, connected)` a late subscriber to `symbol` hears.
fn heard(cache: &TapeCache, symbol: &str) -> Option<(Vec<i64>, Vec<FeedGap>, bool)> {
    let replay = cache.replay(symbol)?;
    let mut times = Vec::new();
    let mut gaps = Vec::new();
    for event in replay.events {
        match event {
            FeedEvent::Backfilled(trades) => {
                times = trades.iter().map(|t| t.timestamp_ms).collect()
            }
            FeedEvent::Continuity(c) => gaps.extend(c.gap),
            _ => panic!("a replay holds only the backfill and its gaps"),
        }
    }
    Some((times, gaps, replay.connected))
}

#[test]
fn a_late_subscriber_hears_the_backfill_the_live_prints_since_and_the_gaps() {
    let mut cache = TapeCache::default();
    cache.live("WINZ26", &[trade(1)]);
    assert!(
        heard(&cache, "WINZ26").is_none(),
        "nothing before the backfill"
    );

    let gap = FeedGap {
        from_ms: 2,
        to_ms: 9,
    };
    cache.backfilled("WINZ26", &[trade(2), trade(9)]);
    cache.gap("WINZ26", FeedContinuity::unrecorded(gap));
    cache.connected(Some("WINZ26"), true);
    cache.live("WINZ26", &[trade(10)]);
    cache.backfilled("WING27", &[trade(5)]);

    assert_eq!(
        heard(&cache, "WINZ26"),
        Some((vec![2, 9, 10], vec![gap], true))
    );
    assert_eq!(heard(&cache, "WING27"), Some((vec![5], vec![], false)));
}

#[test]
fn a_later_backfill_joins_the_tape_without_repeating_it() {
    let mut cache = TapeCache::default();
    let gap = FeedGap {
        from_ms: 3,
        to_ms: 7,
    };
    cache.backfilled("WINZ26", &[trade(1), trade(3)]);
    cache.connected(None, true);
    cache.backfilled("WINZ26", &[trade(1), trade(3), trade(7)]);
    cache.gap("WINZ26", FeedContinuity::unrecorded(gap));
    assert_eq!(
        heard(&cache, "WINZ26"),
        Some((vec![1, 3, 7], vec![gap], false))
    );
    cache.forget("WINZ26");
    assert!(heard(&cache, "WINZ26").is_none());
}

#[test]
fn a_full_cache_drops_its_oldest_prints() {
    let mut cache = TapeCache::default();
    let cap = i64::try_from(MAX_CACHED_PRINTS).expect("fits");
    let day: Vec<Trade> = (0..=cap).map(trade).collect();
    cache.backfilled("WINZ26", &day);
    cache.live("WINZ26", &vec![trade(cap * 2); MAX_CACHED_PRINTS / 8]);
    let (times, _, _) = heard(&cache, "WINZ26").expect("held");
    assert_eq!(times.len(), MAX_CACHED_PRINTS);
    assert_eq!(times.last(), Some(&(cap * 2)));
}
