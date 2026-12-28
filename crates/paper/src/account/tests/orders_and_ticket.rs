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

/// Pulling a target out of a ladder's entry line keeps its stops and says why;
/// a ladder without a stop, and a stop, are set as before.
#[test]
fn a_target_alone_never_removes_the_stops_of_a_ladder() {
    let part = |stop: Option<i64>| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(120)),
    };
    let whole = |stop: Option<i64>, target: Option<i64>| {
        Bracket::whole(stop.map(Decimal::from), target.map(Decimal::from))
    };
    let stopped = Bracket::ladder(&[part(Some(90)), part(None)]).expect("two parts");
    let bare = Bracket::ladder(&[part(None), part(None)]).expect("two parts");
    let rows = [
        (stopped, Leg::TakeProfit, Some(130), stopped),
        (stopped, Leg::TakeProfit, None, stopped),
        (stopped, Leg::StopLoss, Some(92), whole(Some(92), None)),
        (bare, Leg::TakeProfit, Some(130), whole(None, Some(130))),
        (
            whole(Some(90), Some(120)),
            Leg::TakeProfit,
            Some(130),
            whole(Some(90), Some(130)),
        ),
    ];
    for (from, leg, level, to) in rows {
        for held in [false, true] {
            let dir = ScratchDir::new("account-ladder-target");
            let mut account = account(&dir, "LEGX");
            account.seed(&print(0, 100));
            let two = Decimal::from(2);
            let intent = if held {
                OrderIntent::market(Side::Buy, two)
            } else {
                OrderIntent::limit(Side::Buy, two, Decimal::from(95))
            };
            account.place_intent(intent.with_bracket(from));
            account.on_trade(&print(1, 100));
            let owner = if held {
                quantick_trading::BracketTarget::Position
            } else {
                quantick_trading::BracketTarget::Order(account.working_orders()[0].id)
            };
            let _ = account.take_toast();
            account.amend_leg(owner, leg, level.map(Decimal::from));
            let (.., now, _) = account.bracket_owner(owner).expect("it is still there");
            assert_eq!(now, to, "{from:?} {leg:?} {level:?} held {held}");
            let toast = account.take_toast().unwrap_or_default();
            assert_eq!(
                toast.contains("would remove its stops"),
                from == to,
                "{toast}"
            );
        }
    }
}

/// A plain stop on the position and an add's ladder of targets beside it: the
/// target is refused there too.
#[test]
fn a_target_alone_never_removes_the_stop_beside_a_ladder() {
    let dir = ScratchDir::new("account-ladder-beside");
    let mut account = account(&dir, "LEGX");
    account.seed(&print(0, 100));
    let part = |target: i64| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: None,
        take_profit: Some(Decimal::from(target)),
    };
    let targets = Bracket::ladder(&[part(120), part(125)]).expect("two parts");
    let stop = Some(Decimal::from(90));
    for bracket in [Bracket::whole(stop, None), targets] {
        let two = OrderIntent::market(Side::Buy, Decimal::from(2));
        account.place_intent(two.with_bracket(bracket));
        account.on_trade(&print(1, 100));
    }
    let owner = quantick_trading::BracketTarget::Position;
    account.amend_leg(owner, Leg::TakeProfit, Some(Decimal::from(130)));
    let toast = account.take_toast().unwrap_or_default();
    assert!(toast.contains("would remove its stops"), "{toast}");
    assert_eq!(account.venue.position().expect("long").stop_loss, stop);
}
