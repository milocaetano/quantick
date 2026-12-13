use super::*;
use crate::OrderBook;
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn image(side: &[(&str, &str)]) -> Vec<BookLevel> {
    side.iter()
        .map(|(price, quantity)| BookLevel::new(dec(price), dec(quantity)).unwrap())
        .collect()
}

fn differ() -> SnapshotDiffer {
    SnapshotDiffer::new(BookCoverage::Limited {
        levels_per_side: 10,
    })
}

#[test]
fn the_first_image_becomes_a_snapshot() {
    let mut differ = differ();
    let outcome = differ.observe(
        &image(&[("100", "3"), ("99", "5")]),
        &image(&[("101", "4")]),
    );
    let ImageOutcome::Snapshot(snapshot) = outcome else {
        panic!("expected a snapshot, got {outcome:?}");
    };
    assert_eq!(snapshot.last_update_id(), 1);
    // Normalized: ascending by exact price, whatever order the source used.
    assert_eq!(
        snapshot
            .bids()
            .iter()
            .map(|level| level.price())
            .collect::<Vec<_>>(),
        vec![dec("99"), dec("100")]
    );
    assert_eq!(
        snapshot.coverage(),
        BookCoverage::Limited {
            levels_per_side: 10
        }
    );
    assert_eq!(differ.level_counts(), (2, 1));
    assert!(differ.is_initialized());
}

#[test]
fn an_identical_image_publishes_nothing() {
    let mut differ = differ();
    let bids = image(&[("100", "3")]);
    let asks = image(&[("101", "4")]);
    assert!(matches!(
        differ.observe(&bids, &asks),
        ImageOutcome::Snapshot(_)
    ));
    assert_eq!(differ.observe(&bids, &asks), ImageOutcome::Unchanged);
    // A reordered image is still the same image.
    assert_eq!(
        differ.observe(&image(&[("100", "3")]), &image(&[("101", "4")])),
        ImageOutcome::Unchanged
    );
    assert_eq!(differ.last_update_id(), 1);
}

#[test]
fn a_confirmation_is_an_empty_delta_with_the_next_id() {
    let mut differ = differ();
    assert_eq!(differ.confirm(), None, "nothing to confirm before an image");
    differ.observe(&image(&[("100", "3")]), &image(&[("101", "4")]));
    assert_eq!(
        differ.confirm(),
        Some(BookDelta::new(2, 2, Vec::new(), Vec::new()))
    );
    let ImageOutcome::Delta(delta) =
        differ.observe(&image(&[("100", "5")]), &image(&[("101", "4")]))
    else {
        panic!("a changed image is a delta");
    };
    assert_eq!(delta.first_update_id(), 3, "the sequence continues");
}

#[test]
fn only_changed_levels_reach_the_delta() {
    let mut differ = differ();
    differ.observe(
        &image(&[("99", "5"), ("100", "3")]),
        &image(&[("101", "4"), ("102", "7")]),
    );
    // 99 unchanged, 100 shrinks, 98 appears; 101 vanishes, 102 unchanged.
    let outcome = differ.observe(
        &image(&[("98", "2"), ("99", "5"), ("100", "1")]),
        &image(&[("102", "7")]),
    );
    let ImageOutcome::Delta(delta) = outcome else {
        panic!("expected a delta, got {outcome:?}");
    };
    assert_eq!(delta.first_update_id(), 2);
    assert_eq!(delta.final_update_id(), 2);
    assert_eq!(
        delta
            .bids()
            .iter()
            .map(|l| (l.price(), l.quantity()))
            .collect::<Vec<_>>(),
        vec![(dec("98"), dec("2")), (dec("100"), dec("1"))]
    );
    assert_eq!(
        delta
            .asks()
            .iter()
            .map(|l| (l.price(), l.quantity()))
            .collect::<Vec<_>>(),
        vec![(dec("101"), Decimal::ZERO)]
    );
}

#[test]
fn market_orders_and_empty_rows_are_dropped() {
    // MT5 reports market-order rows with price 0 and pads with empties.
    let mut differ = differ();
    let bids = vec![
        // A price-0 row never passes the checked constructor, which is
        // exactly the shape the terminal reports for market orders.
        level(Decimal::ZERO, dec("40")),
        level(dec("100"), dec("3")),
        level(dec("99"), Decimal::ZERO),
    ];
    let ImageOutcome::Snapshot(snapshot) = differ.observe(&bids, &image(&[("101", "1")])) else {
        panic!("expected a snapshot");
    };
    assert_eq!(snapshot.bids().len(), 1);
    assert_eq!(snapshot.bids()[0].price(), dec("100"));
}

#[test]
fn duplicate_prices_are_summed_not_duplicated() {
    let mut differ = differ();
    let ImageOutcome::Snapshot(snapshot) =
        differ.observe(&image(&[("100", "3"), ("100", "4")]), &[])
    else {
        panic!("expected a snapshot");
    };
    assert_eq!(snapshot.bids().len(), 1);
    assert_eq!(snapshot.bids()[0].quantity(), dec("7"));
}

#[test]
fn a_crossed_image_is_rejected_and_the_previous_one_survives() {
    let mut differ = differ();
    differ.observe(&image(&[("100", "3")]), &image(&[("101", "4")]));
    let outcome = differ.observe(&image(&[("102", "3")]), &image(&[("101", "4")]));
    assert_eq!(
        outcome,
        ImageOutcome::Crossed {
            best_bid: dec("102"),
            best_ask: dec("101"),
        }
    );
    assert_eq!(differ.last_update_id(), 1);
    assert_eq!(differ.level_counts(), (1, 1));
    // A locked book (bid == ask) is refused for the same reason.
    assert!(matches!(
        differ.observe(&image(&[("101", "3")]), &image(&[("101", "4")])),
        ImageOutcome::Crossed { .. }
    ));
    // And the stream resumes from the surviving image, no snapshot needed.
    assert!(matches!(
        differ.observe(&image(&[("100", "9")]), &image(&[("101", "4")])),
        ImageOutcome::Delta(_)
    ));
}

#[test]
fn a_reset_starts_a_new_snapshot_without_reusing_update_ids() {
    let mut differ = differ();
    differ.observe(&image(&[("100", "3")]), &image(&[("101", "4")]));
    differ.observe(&image(&[("100", "5")]), &image(&[("101", "4")]));
    assert_eq!(differ.last_update_id(), 2);

    differ.reset();
    assert!(!differ.is_initialized());
    let ImageOutcome::Snapshot(snapshot) =
        differ.observe(&image(&[("100", "3")]), &image(&[("101", "4")]))
    else {
        panic!("expected a fresh snapshot after the reset");
    };
    assert_eq!(snapshot.last_update_id(), 3);
}

#[test]
fn the_emitted_stream_replays_into_an_orderbook() {
    // The whole point: an image-only source drives the same core as a
    // diff-based one, and the book stays equal to the latest image.
    let mut differ = differ();
    let mut book = OrderBook::new();
    let images = [
        (vec![("99", "5"), ("100", "3")], vec![("101", "4")]),
        (vec![("99", "5"), ("100", "8")], vec![("101", "4")]),
        (vec![("99", "5")], vec![("101", "1"), ("102", "6")]),
    ];
    for (bids, asks) in &images {
        match differ.observe(&image(bids), &image(asks)) {
            ImageOutcome::Snapshot(snapshot) => book.install_snapshot(snapshot).unwrap(),
            ImageOutcome::Delta(delta) => {
                book.apply_delta(&delta).unwrap();
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }
    let (last_bids, last_asks) = images.last().unwrap();
    assert_eq!(book.bid_count(), last_bids.len());
    assert_eq!(book.ask_count(), last_asks.len());
    assert_eq!(book.last_update_id(), Some(differ.last_update_id()));
}
