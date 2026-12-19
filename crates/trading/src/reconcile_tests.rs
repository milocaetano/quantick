use proptest::prelude::*;

use super::*;

const WATCHED: &str = "WINZ25";

fn pos(symbol: &str, ticket: u64, net: i64) -> PositionLine {
    PositionLine {
        symbol: symbol.to_owned(),
        ticket: Some(ticket),
        net: Decimal::from(net),
    }
}

fn order(symbol: &str, ticket: u64) -> OrderLine {
    OrderLine {
        ticket,
        symbol: symbol.to_owned(),
        side: Side::Buy,
        volume: Decimal::ONE,
        price: Decimal::from(100),
    }
}

fn summary(symbol: &str, net: i64, positions: usize, orders: usize) -> SymbolSummary {
    SymbolSummary {
        symbol: symbol.to_owned(),
        net: Decimal::from(net),
        positions,
        orders,
    }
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
fn at(ticket: Option<u64>, kind: Kind) -> Mismatch {
    Mismatch {
        symbol: WATCHED.to_owned(),
        ticket,
        kind,
    }
}

#[test]
fn agreeing_views_give_no_mismatch() {
    let expected = Expected {
        positions: vec![pos(WATCHED, 7, 2), pos("WDOF26", 9, -1)],
        orders: vec![order(WATCHED, 11), order("WDOF26", 12)],
    };
    let mut seen = observed(vec![pos(WATCHED, 7, 2)], vec![order(WATCHED, 11)]);
    seen.elsewhere = vec![summary("WDOF26", -1, 1, 1)];
    assert_eq!(reconcile(&expected, &seen), Vec::new());
    assert_eq!(
        reconcile(&Expected::default(), &observed(vec![], vec![])),
        Vec::new()
    );
}

#[test]
fn a_broker_position_the_book_lacks_is_unbooked() {
    let found = reconcile(
        &Expected::default(),
        &observed(vec![pos(WATCHED, 7, -3)], vec![]),
    );
    let want = at(
        Some(7),
        Kind::PositionUnbooked {
            broker: Decimal::from(-3),
        },
    );
    assert_eq!(found, vec![want]);
}

#[test]
fn a_different_net_volume_carries_both_numbers() {
    let expected = Expected {
        positions: vec![pos(WATCHED, 7, 2)],
        orders: vec![],
    };
    let found = reconcile(&expected, &observed(vec![pos(WATCHED, 7, 3)], vec![]));
    let (broker, local) = (Decimal::from(3), Decimal::from(2));
    let want = at(Some(7), Kind::QtyDiffers { broker, local });
    assert_eq!(found, vec![want]);
}

#[test]
fn a_booked_position_the_broker_lacks_is_missing() {
    let expected = Expected {
        positions: vec![pos(WATCHED, 7, 2)],
        orders: vec![],
    };
    let found = reconcile(&expected, &observed(vec![], vec![]));
    let want = at(
        Some(7),
        Kind::PositionMissing {
            local: Decimal::from(2),
        },
    );
    assert_eq!(found, vec![want]);
}

#[test]
fn a_local_order_the_broker_lacks_is_a_ghost() {
    let expected = Expected {
        positions: vec![],
        orders: vec![order(WATCHED, 11)],
    };
    let found = reconcile(&expected, &observed(vec![], vec![]));
    assert_eq!(
        found,
        vec![at(Some(11), Kind::OrderMissing(order(WATCHED, 11)))]
    );
}

#[test]
fn a_broker_order_the_local_view_lacks_is_unknown() {
    let found = reconcile(
        &Expected::default(),
        &observed(vec![], vec![order(WATCHED, 11)]),
    );
    assert_eq!(
        found,
        vec![at(Some(11), Kind::OrderUnknown(order(WATCHED, 11)))]
    );
}

#[test]
fn exposure_on_another_symbol_the_local_view_ignores_is_reported() {
    let mut seen = observed(vec![], vec![]);
    seen.elsewhere = vec![summary("WDOF26", 1, 1, 2), summary("PETR4", 0, 0, 0)];
    let found = reconcile(&Expected::default(), &seen);
    let kind = Kind::ExposureElsewhere {
        broker: summary("WDOF26", 1, 1, 2),
        local_net: Decimal::ZERO,
        local_orders: 0,
    };
    let want = Mismatch {
        symbol: "WDOF26".to_owned(),
        ticket: None,
        kind,
    };
    assert_eq!(found, vec![want]);
}

#[test]
fn another_symbol_is_compared_by_its_summary() {
    let expected = Expected {
        positions: vec![pos("WDOF26", 9, 2)],
        orders: vec![],
    };
    let mut seen = observed(vec![], vec![]);
    seen.elsewhere = vec![summary("WDOF26", 1, 1, 0)];
    let found = reconcile(&expected, &seen);
    let (broker, local) = (Decimal::ONE, Decimal::from(2));
    let qty = Kind::QtyDiffers { broker, local };
    let want = Mismatch {
        symbol: "WDOF26".to_owned(),
        ticket: Some(9),
        kind: qty,
    };
    assert_eq!(found, vec![want]);
    seen.elsewhere.clear();
    let found = reconcile(&expected, &seen);
    let kind = Kind::PositionMissing {
        local: Decimal::from(2),
    };
    let want = Mismatch {
        symbol: "WDOF26".to_owned(),
        ticket: Some(9),
        kind,
    };
    assert_eq!(found, vec![want]);
}

#[test]
fn output_is_sorted_by_symbol_then_kind_then_ticket() {
    let expected = Expected {
        positions: vec![pos(WATCHED, 7, 1)],
        orders: vec![order(WATCHED, 30), order(WATCHED, 20)],
    };
    let mut seen = observed(vec![], vec![order(WATCHED, 15), order(WATCHED, 5)]);
    seen.elsewhere = vec![summary("ZZZ", 1, 1, 0), summary("AAA", -1, 1, 0)];
    let keys: Vec<_> = reconcile(&expected, &seen)
        .iter()
        .map(Mismatch::key)
        .collect();
    let key = |s: &str, k, t| (s.to_owned(), k, t);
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
    let expected = Expected {
        positions: vec![pos(WATCHED, 7, 2)],
        orders: vec![],
    };
    let mut debounce = Persisting::default();
    let first = reconcile(&expected, &observed(vec![pos(WATCHED, 7, 3)], vec![]));
    assert_eq!(debounce.observe(first), Vec::new());
    // The quantity changed, the key did not: it persists, with the new numbers.
    let second = reconcile(&expected, &observed(vec![pos(WATCHED, 7, 4)], vec![]));
    assert_eq!(debounce.observe(second.clone()), second);
    // Cleared once, it has to persist again before it counts.
    assert_eq!(debounce.observe(Vec::new()), Vec::new());
    let third = reconcile(&expected, &observed(vec![pos(WATCHED, 7, 4)], vec![]));
    assert_eq!(debounce.observe(third), Vec::new());
}

fn side() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::Buy), Just(Side::Sell)]
}

prop_compose! {
    fn any_order()(ticket in 0u64..50, sym in 0usize..3, side in side(), volume in 1i64..10, price in 1i64..500) -> OrderLine {
        OrderLine {
            ticket,
            symbol: ["WINZ25", "WDOF26", "PETR4"][sym].to_owned(),
            side,
            volume: Decimal::from(volume),
            price: Decimal::from(price),
        }
    }
}

prop_compose! {
    fn any_position()(ticket in 0u64..50, sym in 0usize..3, net in -5i64..5) -> PositionLine {
        pos(["WINZ25", "WDOF26", "PETR4"][sym], ticket, net)
    }
}

/// The broker's view of exactly what `expected` holds.
fn mirror(expected: &Expected) -> Observed {
    let here = |symbol: &str| symbol == WATCHED;
    let mut seen = observed(
        expected
            .positions
            .iter()
            .filter(|p| here(&p.symbol))
            .cloned()
            .collect(),
        expected
            .orders
            .iter()
            .filter(|o| here(&o.symbol))
            .cloned()
            .collect(),
    );
    for (symbol, (net, _)) in nets(&expected.positions)
        .into_iter()
        .filter(|(s, _)| !here(s))
    {
        let positions = usize::from(!net.is_zero());
        seen.elsewhere.push(SymbolSummary {
            net,
            positions,
            ..summary(symbol, 0, 0, 0)
        });
    }
    for o in expected.orders.iter().filter(|o| !here(&o.symbol)) {
        seen.elsewhere.push(summary(&o.symbol, 0, 0, 1));
    }
    seen
}

proptest! {
    #[test]
    fn the_broker_mirroring_the_book_gives_no_mismatch(
        positions in prop::collection::vec(any_position(), 0..6),
        orders in prop::collection::btree_map(0u64..50, any_order(), 0..6),
    ) {
        let orders = orders.into_iter().map(|(ticket, o)| OrderLine { ticket, ..o }).collect();
        let expected = Expected { positions, orders };
        prop_assert_eq!(reconcile(&expected, &mirror(&expected)), Vec::new());
    }

    #[test]
    fn the_output_is_deterministic_and_sorted(
        positions in prop::collection::vec(any_position(), 0..6),
        orders in prop::collection::vec(any_order(), 0..6),
        seen_positions in prop::collection::vec(any_position(), 0..6),
        seen_orders in prop::collection::vec(any_order(), 0..6),
    ) {
        let expected = Expected { positions, orders };
        let seen = observed(seen_positions, seen_orders);
        let first = reconcile(&expected, &seen);
        prop_assert_eq!(&first, &reconcile(&expected.clone(), &seen.clone()));
        let keys: Vec<_> = first.iter().map(Mismatch::key).collect();
        prop_assert!(keys.windows(2).all(|w| w[0] <= w[1]));
    }
}
