use super::*;

/// B3's real offset: server time is UTC−3.
const OFFSET_S: i64 = -10_800;

fn wire(levels: &[(&str, &str)]) -> Vec<WireLevel> {
    levels
        .iter()
        .map(|(price, quantity)| WireLevel((*price).to_string(), (*quantity).to_string()))
        .collect()
}

fn image(seq: u64, time_ms: i64, bids: &[(&str, &str)], asks: &[(&str, &str)]) -> Book {
    Book {
        seq,
        time_ms,
        bids: wire(bids),
        asks: wire(asks),
    }
}

fn mapper() -> BookMapper {
    BookMapper::new("WIN$N", 7, Some(20), Some("5"), OFFSET_S)
}

#[test]
fn the_first_image_is_a_snapshot_in_utc_with_the_declared_tick_size() {
    let mut mapper = mapper();
    let event = mapper
        .map(&image(
            1,
            1_000,
            &[("177795", "3"), ("177790", "12")],
            &[("177800", "5")],
        ))
        .expect("first image publishes a snapshot");
    let DepthEvent::Snapshot {
        symbol,
        generation,
        observed_at_ms,
        effective_at_ms,
        price_step,
        snapshot,
    } = event
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(symbol, "WIN$N");
    assert_eq!(generation, 7);
    // Server time minus the declared offset: 1000 - (-10_800_000).
    assert_eq!(observed_at_ms, 1_000 + 10_800_000);
    assert_eq!(effective_at_ms, observed_at_ms);
    assert_eq!(price_step, Some(Decimal::from(5)));
    assert_eq!(snapshot.bids().len(), 2);
    assert_eq!(
        snapshot.coverage(),
        BookCoverage::Window {
            levels_per_side: 20
        }
    );
    assert!(mapper.is_synchronized());
}

#[test]
fn an_identical_image_soon_after_the_last_event_publishes_nothing() {
    let mut mapper = mapper();
    let picture = image(1, 1_000, &[("177795", "3")], &[("177800", "5")]);
    assert!(mapper.map(&picture).is_some());
    assert!(
        mapper
            .map(&image(2, 1_010, &[("177795", "3")], &[("177800", "5")]))
            .is_none()
    );
    assert_eq!(mapper.stats.unchanged, 1);
    assert_eq!(mapper.stats.deltas, 0);
}

/// The bridge re-reads an unchanged DOM and sends it again: that is an
/// observation that the book still stood at that instant. It is published
/// as an empty delta so the book clock reaches it — without it, a book
/// that changes three times a second stops short of every newer print.
#[test]
fn an_identical_image_confirms_the_book_at_its_own_instant() {
    let mut mapper = mapper();
    let mut book = quantick_orderbook::OrderBook::new();
    let mut apply = |event: Option<DepthEvent>| match event {
        Some(DepthEvent::Snapshot { snapshot, .. }) => {
            book.install_snapshot(snapshot).unwrap();
            None
        }
        Some(DepthEvent::Update {
            event_time_ms,
            delta,
            ..
        }) => {
            let outcome = book.apply_delta(&delta).unwrap();
            Some((event_time_ms, delta, outcome))
        }
        other => panic!("unexpected event {other:?}"),
    };

    apply(mapper.map(&image(1, 1_000, &[("177795", "3")], &[("177800", "5")])));
    let (confirmed_ms, confirmation, outcome) =
        apply(mapper.map(&image(2, 1_100, &[("177795", "3")], &[("177800", "5")])))
            .expect("an identical image a confirmation interval later is published");
    assert_eq!(confirmed_ms, 1_100 + 10_800_000);
    assert!(confirmation.bids().is_empty() && confirmation.asks().is_empty());
    assert_eq!(
        outcome,
        quantick_orderbook::ApplyOutcome::Applied {
            first_update_id: 2,
            final_update_id: 2,
            changed_levels: 0,
        },
        "a confirmation is a real, sequenced event that changes no level"
    );

    // The next real change continues the sequence: no gap, no stale id.
    let (_, delta, _) = apply(mapper.map(&image(3, 1_120, &[("177795", "4")], &[("177800", "5")])))
        .expect("a changed image publishes a delta");
    assert_eq!(delta.first_update_id(), 3);
    assert_eq!(mapper.stats.deltas, 1);
    assert_eq!(mapper.stats.confirmed, 1);
    assert_eq!(mapper.stats.unchanged, 0);
}

/// The Python bridge resends an unchanged DOM every 50 ms of its own
/// monotonic clock but stamps each image with the terminal's time, so
/// the spacing the mapper sees jitters around the cadence. Every
/// confirmation must still reach the book, and the ledger must balance.
#[test]
fn every_confirmation_at_the_bridge_cadence_is_published_despite_jitter() {
    let mut mapper = mapper();
    let mut book = quantick_orderbook::OrderBook::new();
    let bids = [("177795", "3")];
    let asks = [("177800", "5")];
    let mut stamp = 1_000;
    let Some(DepthEvent::Snapshot { snapshot, .. }) = mapper.map(&image(1, stamp, &bids, &asks))
    else {
        panic!("the first image is a snapshot");
    };
    book.install_snapshot(snapshot).unwrap();

    let mut book_ms = None;
    for (seq, spacing) in (2..).zip([49, 51, 50, 48, 52, 50, 49, 51, 50]) {
        stamp += spacing;
        match mapper.map(&image(seq, stamp, &bids, &asks)) {
            Some(DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            }) => {
                assert!(delta.bids().is_empty() && delta.asks().is_empty());
                book.apply_delta(&delta)
                    .expect("a confirmation stays in sequence");
                book_ms = Some(event_time_ms);
            }
            other => panic!("the confirmation at {stamp} was not published: {other:?}"),
        }
    }

    assert_eq!(
        book_ms,
        Some(stamp - OFFSET_S * 1000),
        "the book reaches the newest stamp"
    );
    assert_eq!(mapper.stats.confirmed, 9);
    assert_eq!(mapper.stats.unchanged, 0);
    assert_eq!(
        mapper.stats.published(),
        10,
        "a snapshot and nine confirmations"
    );
    assert_eq!(
        mapper.stats.images,
        mapper.stats.published() + mapper.stats.skipped(),
        "every image is published or skipped"
    );
}

#[test]
fn a_changed_image_publishes_only_the_levels_that_moved() {
    let mut mapper = mapper();
    mapper.map(&image(
        1,
        1_000,
        &[("177795", "3"), ("177790", "12")],
        &[("177800", "5")],
    ));
    let event = mapper
        .map(&image(
            2,
            1_500,
            &[("177795", "1"), ("177790", "12")],
            &[("177800", "5")],
        ))
        .expect("a changed image publishes a delta");
    let DepthEvent::Update {
        event_time_ms,
        delta,
        ..
    } = event
    else {
        panic!("expected an update");
    };
    assert_eq!(event_time_ms, 1_500 + 10_800_000);
    assert_eq!(delta.bids().len(), 1);
    assert_eq!(delta.bids()[0].quantity(), Decimal::ONE);
    assert!(delta.asks().is_empty());
}

#[test]
fn market_order_rows_are_skipped_and_counted() {
    let mut mapper = mapper();
    let event = mapper
        .map(&image(
            1,
            1_000,
            &[("0", "40"), ("177795", "3")],
            &[("177800", "5")],
        ))
        .expect("a snapshot");
    let DepthEvent::Snapshot { snapshot, .. } = event else {
        panic!("expected a snapshot");
    };
    assert_eq!(snapshot.bids().len(), 1);
    assert_eq!(mapper.stats.market_rows, 1);
}

#[test]
fn a_malformed_image_is_rejected_whole_and_the_previous_one_stands() {
    let mut mapper = mapper();
    mapper.map(&image(1, 1_000, &[("177795", "3")], &[("177800", "5")]));
    assert!(
        mapper
            .map(&image(
                2,
                1_100,
                &[("not-a-price", "3")],
                &[("177800", "5")]
            ))
            .is_none()
    );
    assert!(
        mapper
            .map(&image(3, 1_200, &[("177795", "-3")], &[("177800", "5")]))
            .is_none()
    );
    assert_eq!(mapper.stats.malformed, 2);
    // The surviving image still diffs normally.
    let event = mapper.map(&image(4, 1_300, &[("177795", "9")], &[("177800", "5")]));
    assert!(matches!(event, Some(DepthEvent::Update { .. })));
}

#[test]
fn a_crossed_auction_image_is_rejected_and_counted() {
    let mut mapper = mapper();
    mapper.map(&image(1, 1_000, &[("177795", "3")], &[("177800", "5")]));
    assert!(
        mapper
            .map(&image(2, 1_100, &[("177805", "3")], &[("177800", "5")]))
            .is_none()
    );
    assert_eq!(mapper.stats.crossed, 1);
    assert_eq!(mapper.stats.published(), 1);
}

#[test]
fn a_backwards_timestamp_is_held_not_published_backwards() {
    let mut mapper = mapper();
    mapper.map(&image(1, 5_000, &[("177795", "3")], &[("177800", "5")]));
    let event = mapper
        .map(&image(2, 4_000, &[("177795", "9")], &[("177800", "5")]))
        .expect("a delta");
    let DepthEvent::Update { event_time_ms, .. } = event else {
        panic!("expected an update");
    };
    assert_eq!(event_time_ms, 5_000 + 10_800_000);
    assert_eq!(mapper.stats.clamped_timestamps, 1);
}

#[test]
fn a_restart_opens_a_new_generation_with_a_fresh_snapshot() {
    let mut mapper = mapper();
    mapper.map(&image(1, 1_000, &[("177795", "3")], &[("177800", "5")]));
    mapper.restart(8);
    let event = mapper
        .map(&image(2, 1_100, &[("177795", "3")], &[("177800", "5")]))
        .expect("a fresh snapshot after the restart");
    let DepthEvent::Snapshot {
        generation,
        snapshot,
        ..
    } = event
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(generation, 8);
    // Update ids never restart, so a late event from the old generation
    // can never look current.
    assert_eq!(snapshot.last_update_id(), 2);
}

#[test]
fn an_undeclared_tick_size_stays_undeclared() {
    // Never invent a price grid: the consumer falls back to its own
    // heuristic and labels it, rather than trusting a made-up step.
    let mut mapper = BookMapper::new("WIN$N", 1, None, None, OFFSET_S);
    let event = mapper
        .map(&image(1, 1_000, &[("177795", "3")], &[("177800", "5")]))
        .expect("a snapshot");
    let DepthEvent::Snapshot {
        price_step,
        snapshot,
        ..
    } = event
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(price_step, None);
    assert_eq!(
        snapshot.coverage(),
        BookCoverage::Window {
            levels_per_side: ASSUMED_BOOK_LEVELS
        }
    );
}
