use proptest::prelude::*;

use super::*;

const WATCHED: &str = "WINZ25";

fn pos(ticket: u64, net: i64) -> PositionLine {
    PositionLine {
        ticket: Some(ticket),
        net: Decimal::from(net),
    }
}

fn order(ticket: u64) -> OrderLine {
    OrderLine {
        ticket,
        side: Side::Buy,
        volume: Decimal::ONE,
        price: Decimal::from(100),
    }
}

fn summary(symbol: &str, net: i64, positions: u32, orders: u32) -> SymbolSummary {
    SymbolSummary {
        symbol: symbol.to_owned(),
        net: Decimal::from(net),
        positions,
        orders,
    }
}

fn expected(positions: Vec<PositionLine>, orders: Vec<OrderLine>) -> Expected {
    Expected { positions, orders }
}

fn observed(positions: Vec<PositionLine>, orders: Vec<OrderLine>) -> Observed {
    Observed {
        watched: WATCHED.to_owned(),
        positions,
        orders,
        elsewhere: Vec::new(),
    }
}

/// A mismatch on the watched symbol.
fn at(ticket: Option<u64>, kind: MismatchKind) -> Mismatch {
    Mismatch {
        symbol: WATCHED.to_owned(),
        ticket,
        kind,
    }
}

#[test]
fn agreeing_views_give_no_mismatch() {
    let local = expected(vec![pos(7, 2)], vec![order(11)]);
    let seen = observed(vec![pos(7, 2)], vec![order(11)]);
    assert_eq!(reconcile(&local, &seen), Vec::new());
    assert_eq!(
        reconcile(&Expected::default(), &observed(vec![], vec![])),
        Vec::new()
    );
}

#[test]
fn a_broker_position_the_book_lacks_is_unbooked() {
    let found = reconcile(&Expected::default(), &observed(vec![pos(7, -3)], vec![]));
    let broker = Decimal::from(-3);
    assert_eq!(
        found,
        vec![at(Some(7), MismatchKind::PositionUnbooked { broker })]
    );
}

#[test]
fn a_different_net_volume_carries_both_numbers() {
    let local = expected(vec![pos(7, 2)], vec![]);
    let found = reconcile(&local, &observed(vec![pos(7, 3)], vec![]));
    let (broker, local) = (Decimal::from(3), Decimal::from(2));
    let want = at(Some(7), MismatchKind::QtyDiffers { broker, local });
    assert_eq!(found, vec![want]);
}

#[test]
fn a_booked_position_the_broker_lacks_is_missing() {
    let found = reconcile(
        &expected(vec![pos(7, 2)], vec![]),
        &observed(vec![], vec![]),
    );
    let local = Decimal::from(2);
    assert_eq!(
        found,
        vec![at(Some(7), MismatchKind::PositionMissing { local })]
    );
}

#[test]
fn a_local_order_the_broker_lacks_is_a_ghost() {
    let found = reconcile(
        &expected(vec![], vec![order(11)]),
        &observed(vec![], vec![]),
    );
    assert_eq!(
        found,
        vec![at(Some(11), MismatchKind::OrderMissing(order(11)))]
    );
}

#[test]
fn a_broker_order_the_local_view_lacks_is_unknown() {
    let found = reconcile(&Expected::default(), &observed(vec![], vec![order(11)]));
    assert_eq!(
        found,
        vec![at(Some(11), MismatchKind::OrderUnknown(order(11)))]
    );
}

#[test]
fn open_exposure_on_another_symbol_is_reported() {
    let mut seen = observed(vec![], vec![]);
    seen.elsewhere = vec![summary("WDOF26", 1, 1, 2), summary("PETR4", 0, 0, 0)];
    let want = Mismatch {
        symbol: "WDOF26".to_owned(),
        ticket: None,
        kind: MismatchKind::ExposureElsewhere(summary("WDOF26", 1, 1, 2)),
    };
    assert_eq!(reconcile(&Expected::default(), &seen), vec![want]);
}

#[test]
fn a_flip_from_short_to_long_differs_in_quantity() {
    let local = expected(vec![pos(7, -2)], vec![]);
    let found = reconcile(&local, &observed(vec![pos(8, 1)], vec![]));
    let (broker, local) = (Decimal::ONE, Decimal::from(-2));
    assert_eq!(
        found,
        vec![at(Some(8), MismatchKind::QtyDiffers { broker, local })]
    );
}

#[test]
fn several_broker_lines_net_before_comparing() {
    let local = expected(vec![pos(7, 2)], vec![]);
    let lines = vec![pos(8, 3), pos(7, -1)];
    assert_eq!(reconcile(&local, &observed(lines, vec![])), Vec::new());
}

#[test]
fn volumes_compare_by_value_not_by_scale() {
    let line = |net| PositionLine { net, ticket: None };
    let local = expected(vec![line(Decimal::new(10, 1))], vec![]);
    let seen = observed(vec![line(Decimal::new(100, 2))], vec![]);
    assert_eq!(reconcile(&local, &seen), Vec::new());
}

#[test]
fn a_summary_of_the_watched_symbol_is_ignored() {
    let mut seen = observed(vec![], vec![]);
    seen.elsewhere = vec![summary(WATCHED, 5, 1, 1)];
    assert_eq!(reconcile(&Expected::default(), &seen), Vec::new());
}

#[test]
fn an_empty_watched_symbol_reports_nothing() {
    let seen = Observed {
        watched: String::new(),
        ..observed(vec![pos(1, 1)], vec![])
    };
    assert_eq!(reconcile(&Expected::default(), &seen), Vec::new());
}

#[test]
fn output_is_sorted_by_symbol_then_kind_then_ticket() {
    let local = expected(vec![pos(7, 1)], vec![order(30), order(20)]);
    let mut seen = observed(vec![], vec![order(15), order(5)]);
    seen.elsewhere = vec![summary("ZZZ", 1, 1, 0), summary("AAA", -1, 1, 0)];
    let keys: Vec<_> = reconcile(&local, &seen).iter().map(Mismatch::key).collect();
    let key = |s: &str, k, t| MismatchKey(s.to_owned(), k, t);
    let want = vec![
        key("AAA", 5, None),
        key(WATCHED, 2, Some(7)),
        key(WATCHED, 3, Some(20)),
        key(WATCHED, 3, Some(30)),
        key(WATCHED, 4, Some(5)),
        key(WATCHED, 4, Some(15)),
        key("ZZZ", 5, None),
    ];
    assert_eq!(keys, want);
}

#[test]
fn a_mismatch_counts_once_it_persists_across_two_snapshots() {
    let local = expected(vec![pos(7, 2)], vec![]);
    let mut debounce = Persisting::default();
    let first = reconcile(&local, &observed(vec![pos(7, 3)], vec![]));
    assert_eq!(debounce.observe(first), Vec::new());
    // The quantity changed, the key did not: it persists, with the new numbers.
    let second = reconcile(&local, &observed(vec![pos(7, 4)], vec![]));
    assert_eq!(debounce.observe(second.clone()), second);
    // Cleared once, it has to persist again before it counts.
    assert_eq!(debounce.observe(Vec::new()), Vec::new());
    let third = reconcile(&local, &observed(vec![pos(7, 4)], vec![]));
    assert_eq!(debounce.observe(third), Vec::new());
}

fn side() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::Buy), Just(Side::Sell)]
}

prop_compose! {
    fn any_order()(ticket in 0u64..50, side in side(), volume in 1i64..10, price in 1i64..500) -> OrderLine {
        OrderLine {
            ticket,
            side,
            volume: Decimal::from(volume),
            price: Decimal::from(price),
        }
    }
}

prop_compose! {
    fn any_position()(ticket in 0u64..50, net in -5i64..5) -> PositionLine {
        pos(ticket, net)
    }
}

prop_compose! {
    fn any_summary()(sym in 0usize..3, net in -5i64..5, positions in 0u32..3, orders in 0u32..3) -> SymbolSummary {
        summary(["WINZ25", "WDOF26", "PETR4"][sym], net, positions, orders)
    }
}

proptest! {
    #[test]
    fn the_broker_mirroring_the_book_gives_no_mismatch(
        positions in prop::collection::vec(any_position(), 0..6),
        orders in prop::collection::btree_map(0u64..50, any_order(), 0..6),
    ) {
        let orders: Vec<_> = orders.into_iter().map(|(ticket, o)| OrderLine { ticket, ..o }).collect();
        let local = expected(positions.clone(), orders.clone());
        prop_assert_eq!(reconcile(&local, &observed(positions, orders)), Vec::new());
    }

    #[test]
    fn the_output_is_deterministic_and_sorted(
        positions in prop::collection::vec(any_position(), 0..6),
        orders in prop::collection::vec(any_order(), 0..6),
        seen_positions in prop::collection::vec(any_position(), 0..6),
        seen_orders in prop::collection::vec(any_order(), 0..6),
        elsewhere in prop::collection::vec(any_summary(), 0..4),
    ) {
        let local = expected(positions, orders);
        let seen = Observed { elsewhere, ..observed(seen_positions, seen_orders) };
        let first = reconcile(&local, &seen);
        prop_assert_eq!(&first, &reconcile(&local.clone(), &seen.clone()));
        let keys: Vec<_> = first.iter().map(Mismatch::key).collect();
        prop_assert!(keys.windows(2).all(|w| w[0] <= w[1]));
    }
}

#[test]
fn a_mismatch_reads_in_the_traders_words() {
    let at = |ticket, kind| Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket,
        kind,
    };
    let (two, one) = (Decimal::from(2), Decimal::ONE);
    let cases = [
        (
            at(Some(7), MismatchKind::PositionUnbooked { broker: two }),
            "WINZ26 position: broker 2, book 0",
        ),
        (
            at(
                Some(7),
                MismatchKind::QtyDiffers {
                    broker: two,
                    local: one,
                },
            ),
            "WINZ26 position: broker 2, book 1",
        ),
        (
            at(None, MismatchKind::PositionMissing { local: one }),
            "WINZ26 position: broker 0, book 1",
        ),
        (
            at(Some(9), MismatchKind::OrderMissing(order(9))),
            "order 9 gone at the broker: buy 1 @ 100",
        ),
        (
            at(Some(9), MismatchKind::OrderUnknown(order(9))),
            "order 9 unknown to the book: buy 1 @ 100",
        ),
        (
            at(
                None,
                MismatchKind::ExposureElsewhere(summary("WINZ26", -1, 1, 0)),
            ),
            "own exposure on WINZ26: net -1",
        ),
    ];
    for (mismatch, words) in cases {
        assert_eq!(mismatch.to_string(), words);
    }
}
