#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]
use super::*;

fn level(price: &str, size: &str) -> RawLevel {
    RawLevel {
        price: price.to_owned(),
        size: size.to_owned(),
        n: 1,
    }
}

fn image(time: i64, bid_size: &str) -> BookImage {
    BookImage {
        coin: "BTC".to_owned(),
        time,
        levels: [
            vec![level("100", bid_size), level("99", "3")],
            vec![level("101", "4"), level("102", "5")],
        ],
    }
}

#[test]
fn first_image_is_limited_snapshot_then_changes_are_deltas() {
    let mut mapper = BookMapper::new("btc", 7);
    let Some(DepthEvent::Snapshot {
        generation,
        snapshot,
        price_step,
        ..
    }) = mapper.map(&image(1_000, "2")).unwrap()
    else {
        panic!("expected snapshot");
    };
    assert_eq!(generation, 7);
    assert_eq!(price_step, None);
    assert_eq!(
        snapshot.coverage(),
        BookCoverage::Window {
            levels_per_side: HYPERLIQUID_LEVELS_PER_SIDE
        }
    );
    let Some(DepthEvent::Update { delta, .. }) = mapper.map(&image(1_500, "8")).unwrap() else {
        panic!("expected delta");
    };
    assert_eq!(delta.bids().len(), 1);
    assert_eq!(mapper.stats.snapshots, 1);
    assert_eq!(mapper.stats.deltas, 1);
}

#[test]
fn reconnect_starts_a_new_generation_without_reusing_update_id() {
    let mut mapper = BookMapper::new("BTC", 1);
    let first = mapper.map(&image(1_000, "2")).unwrap().unwrap();
    let first_id = match first {
        DepthEvent::Snapshot { snapshot, .. } => snapshot.last_update_id(),
        _ => unreachable!(),
    };
    mapper.restart(2);
    let second = mapper.map(&image(2_000, "2")).unwrap().unwrap();
    let DepthEvent::Snapshot {
        generation,
        snapshot,
        ..
    } = second
    else {
        panic!("expected replacement snapshot");
    };
    assert_eq!(generation, 2);
    assert!(snapshot.last_update_id() > first_id);
}

#[test]
fn malformed_level_rejects_the_entire_image() {
    let mut mapper = BookMapper::new("BTC", 1);
    let mut malformed = image(1_000, "2");
    malformed.levels[1][0].price = "oops".to_owned();
    assert!(matches!(
        mapper.map(&malformed),
        Err(BookMapError::Price { side: "ask", .. })
    ));
    assert!(!mapper.is_synchronized());
    assert_eq!(mapper.stats.malformed, 1);
}

#[test]
fn backwards_time_rejects_the_entire_image_and_preserves_state() {
    let mut mapper = BookMapper::new("BTC", 1);
    let initial = mapper.map(&image(2_000, "2")).unwrap().unwrap();
    let DepthEvent::Snapshot { snapshot, .. } = initial else {
        panic!("expected initial snapshot");
    };
    let initial_update_id = snapshot.last_update_id();
    let status_before = mapper.synchronized_status();

    assert_eq!(
        mapper.map(&image(1_999, "3")),
        Err(BookMapError::TimestampRegression {
            last_published_ms: 2_000,
            got_ms: 1_999,
        })
    );
    assert_eq!(mapper.synchronized_status(), status_before);
    assert_eq!(mapper.stats.snapshots, 1);
    assert_eq!(mapper.stats.deltas, 0);
    assert_eq!(mapper.stats.malformed, 1);
    assert_eq!(mapper.stats.timestamp_regressions, 1);

    let event = mapper.map(&image(2_001, "3")).unwrap().unwrap();
    let DepthEvent::Update {
        event_time_ms,
        delta,
        ..
    } = event
    else {
        panic!("expected delta after rejected image");
    };
    assert_eq!(event_time_ms, 2_001);
    assert_eq!(delta.first_update_id(), initial_update_id + 1);
    assert_eq!(delta.final_update_id(), initial_update_id + 1);
    assert_eq!(delta.bids().len(), 1);
}

#[test]
fn an_oversized_side_is_rejected_before_any_book_is_published() {
    let mut mapper = BookMapper::new("BTC", 1);
    let mut oversized = image(1_000, "2");
    oversized.levels[0] = (0..=HYPERLIQUID_LEVELS_PER_SIDE)
        .map(|offset| level(&(100_u64.saturating_sub(offset as u64)).to_string(), "1"))
        .collect();

    assert_eq!(
        mapper.map(&oversized),
        Err(BookMapError::LevelCount {
            side: "bid",
            got: HYPERLIQUID_LEVELS_PER_SIDE + 1,
            max: HYPERLIQUID_LEVELS_PER_SIDE,
        })
    );
    assert!(!mapper.is_synchronized());
    assert_eq!(mapper.stats.malformed, 1);
}

#[test]
fn an_empty_visible_book_is_published_without_inventing_levels() {
    let mut mapper = BookMapper::new("BTC", 1);
    let empty = BookImage {
        coin: "BTC".to_owned(),
        time: 1_000,
        levels: [Vec::new(), Vec::new()],
    };

    let Some(DepthEvent::Snapshot { snapshot, .. }) = mapper.map(&empty).unwrap() else {
        panic!("expected an empty factual snapshot");
    };
    assert!(snapshot.bids().is_empty());
    assert!(snapshot.asks().is_empty());
    assert!(mapper.is_synchronized());
    assert_eq!(mapper.stats.snapshots, 1);
}
