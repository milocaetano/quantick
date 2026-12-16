use super::*;

/// A cancel removes the named order and says so with a user cancellation.
#[test]
fn cancelling_an_order_removes_it_and_tells_the_host_why() {
    let dir = ScratchDir::new("account-cancel-order");
    let mut account = account(&dir, "CNCLX");
    account.seed(&print(0, 100));
    let first = rest_limit(&mut account, 95);
    let second = rest_limit(&mut account, 90);

    let events = account.cancel_order(first);

    assert!(
        matches!(
            events.as_slice(),
            [VenueEvent::Cancelled { order, reason: quantick_trading::CancelReason::User }]
                if order.id == first
        ),
        "one user cancellation of the named order: {events:?}"
    );
    let ids: Vec<_> = account.working_orders().iter().map(|o| o.id).collect();
    assert_eq!(ids, vec![second], "only the other order is left");
}

/// A reprice moves the price and nothing else: same id, same size, and the
/// venue says it was updated rather than replaced.
#[test]
fn amending_an_order_price_moves_it_in_place() {
    let dir = ScratchDir::new("account-amend-order");
    let mut account = account(&dir, "AMNDX");
    account.seed(&print(0, 100));
    let first = rest_limit(&mut account, 95);
    let second = rest_limit(&mut account, 90);
    let before = account.working_orders().to_vec();

    let events = account.amend_order_price(first, Decimal::from(97));

    assert!(
        matches!(events.as_slice(), [VenueEvent::Updated(order)] if order.id == first),
        "one update of the named order: {events:?}"
    );
    let after = account.working_orders();
    assert_eq!(after.len(), 2, "no order was added or removed");
    let moved = after.iter().find(|o| o.id == first).expect("same id");
    assert_eq!(moved.price, Some(Decimal::from(97)), "the price moved");
    assert_eq!(moved.quantity, before[0].quantity, "the size did not");
    let other = after.iter().find(|o| o.id == second).expect("neighbour");
    assert_eq!(*other, before[1], "the other order is untouched");
}

/// A leg on a working order is judged against the order's own price, not
/// the market's: a buy limit at 95 takes no stop at 96, and the refusal
/// names the leg.
#[test]
fn a_working_orders_leg_is_judged_against_the_order_not_the_market() {
    let dir = ScratchDir::new("account-order-leg");
    let mut account = account(&dir, "LEGX");
    account.seed(&print(0, 100));
    let id = rest_limit(&mut account, 95);

    account.amend_leg(
        quantick_trading::BracketTarget::Order(id),
        Leg::StopLoss,
        Some(Decimal::from(96)),
    );
    assert_eq!(account.working_orders()[0].bracket.stop_loss(), None);
    let toast = account.peek_toast().expect("the refusal teaches");
    assert!(toast.contains("stop loss"), "{toast}");
}
