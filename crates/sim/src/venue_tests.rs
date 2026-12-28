use quantick_engine::Side;
use quantick_trading::fake::print_at;

use super::*;

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

/// The port reaches the same simulator the `Command` API does — one
/// engine behind both doors, never two code paths that can drift.
#[test]
fn the_port_places_the_same_order_the_command_api_does() {
    let mut through_port = Simulator::new();
    through_port.seed(&print_at(0, dec(100), 0));
    let events = TradingVenue::submit(
        &mut through_port,
        OrderIntent::limit(Side::Buy, dec(2), dec(95)),
    );
    assert!(matches!(events.as_slice(), [VenueEvent::Placed(_)]));

    let mut through_command = Simulator::new();
    through_command.seed(&print_at(0, dec(100), 0));
    through_command.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(2),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });

    assert_eq!(through_port.orders(), through_command.orders());
}

/// A refusal travels through the port unchanged: the messages are the
/// curriculum, and a port that swallowed them would teach nothing.
#[test]
fn a_refusal_reaches_the_caller_through_the_port() {
    let mut sim = Simulator::new();
    sim.seed(&print_at(0, dec(100), 0));
    let events = TradingVenue::submit(&mut sim, OrderIntent::limit(Side::Buy, dec(1), dec(105)));
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::LimitOnWrongSide(
            Side::Buy
        ))]
    );
}

/// `BracketTarget` is the whole point of the enum: the same call reaches
/// a working order's legs or the position's, and never the wrong one.
#[test]
fn bracket_target_separates_the_order_from_the_position() {
    let mut sim = Simulator::new();
    sim.seed(&print_at(0, dec(100), 0));
    TradingVenue::submit(&mut sim, OrderIntent::limit(Side::Buy, dec(1), dec(95)));
    let id = sim.orders()[0].id;

    TradingVenue::amend_bracket(
        &mut sim,
        BracketTarget::Order(id),
        Bracket::whole(Some(dec(90)), Some(dec(110))),
    );
    assert_eq!(sim.orders()[0].bracket.stop_loss(), Some(dec(90)));
    // No position exists yet, so the position-targeted call refuses
    // rather than quietly addressing the order.
    let events = TradingVenue::amend_bracket(
        &mut sim,
        BracketTarget::Position,
        Bracket::whole(Some(dec(90)), None),
    );
    assert_eq!(events, vec![VenueEvent::Rejected(RejectReason::NoPosition)]);
}

/// `in_flight` counts what neither `position` nor `working_orders`
/// shows: a market order between the click and the print.
#[test]
fn a_market_order_is_in_flight_until_the_next_print() {
    let mut sim = Simulator::new();
    sim.seed(&print_at(0, dec(100), 0));
    TradingVenue::submit(&mut sim, OrderIntent::market(Side::Buy, dec(1)));
    assert_eq!(TradingVenue::in_flight(&sim), 1);
    assert!(!TradingVenue::is_idle(&sim));

    TradingVenue::on_trade(&mut sim, &print_at(1, dec(100), 1_000));
    assert_eq!(TradingVenue::in_flight(&sim), 0);
    assert!(TradingVenue::position(&sim).is_some());
}

/// Every command reaches the same state through the port as through
/// `apply` — the guarantee that makes `dispatch` safe to route the
/// strategy kernel through.
#[test]
fn dispatch_and_apply_agree_on_every_command() {
    let script = |place_through_port: bool| {
        let mut sim = Simulator::new();
        sim.seed(&print_at(0, dec(100), 0));
        fn run(sim: &mut Simulator, through_port: bool, command: Command) {
            if through_port {
                let _ = command.dispatch(sim as &mut dyn TradingVenue);
            } else {
                let _ = sim.apply(command);
            }
        }
        run(
            &mut sim,
            place_through_port,
            Command::PlaceLimit {
                side: Side::Buy,
                quantity: dec(2),
                price: dec(95),
                bracket: Bracket::none(),
                cancel_at: Some(dec(120)),
                flat_only: true,
            },
        );
        run(
            &mut sim,
            place_through_port,
            Command::PlaceStop {
                side: Side::Buy,
                quantity: dec(1),
                trigger: dec(105),
                bracket: Bracket::whole(Some(dec(101)), None),
            },
        );
        run(
            &mut sim,
            place_through_port,
            Command::SetOrderBracket {
                id: OrderId(0),
                bracket: Bracket::whole(Some(dec(90)), Some(dec(99))),
            },
        );
        run(
            &mut sim,
            place_through_port,
            Command::ModifyOrder {
                id: OrderId(0),
                price: dec(94),
            },
        );
        run(
            &mut sim,
            place_through_port,
            Command::PlaceMarket {
                side: Side::Buy,
                quantity: dec(1),
                bracket: Bracket::none(),
            },
        );
        sim.on_trade(&print_at(1, dec(100), 1_000));
        run(
            &mut sim,
            place_through_port,
            Command::SetBracket {
                stop_loss: Some(dec(95)),
                take_profit: Some(dec(115)),
            },
        );
        run(
            &mut sim,
            place_through_port,
            Command::ClosePartial { quantity: dec(1) },
        );
        sim.on_trade(&print_at(2, dec(102), 2_000));
        sim
    };

    let through_port = script(true);
    let through_apply = script(false);
    assert_eq!(through_port.orders(), through_apply.orders());
    assert_eq!(through_port.position(), through_apply.position());
    assert_eq!(
        through_port.closed_trades(),
        through_apply.closed_trades(),
        "the same commands close the same round trips"
    );
}

#[test]
fn what_queued_closes_take_off_is_never_more_than_is_open() {
    let mut sim = Simulator::new();
    sim.on_trade(&print_at(1, dec(100), 1_000));
    TradingVenue::submit(&mut sim, OrderIntent::market(Side::Sell, dec(3)));
    assert_eq!(sim.closing(), dec(0), "an entry is no close");
    sim.on_trade(&print_at(2, dec(100), 2_000));
    for (amount, closing) in [
        (CloseAmount::Partial(dec(1)), 1),
        (CloseAmount::Partial(dec(1)), 2),
        (CloseAmount::All, 3),
    ] {
        sim.close(amount);
        assert_eq!(sim.closing(), dec(closing), "{amount:?}");
    }
    sim.on_trade(&print_at(3, dec(100), 3_000));
    assert_eq!(sim.closing(), dec(0));
}

/// An order told to only reduce fills for what is open, and its rest goes on
/// working; any other fills whole.
#[test]
fn an_order_that_may_only_reduce_never_opens() {
    // What is held at its price, whether it was told, and what is held after.
    for (held, told, after, left) in [
        (3, true, None, Some(1)),
        (4, true, None, None),
        (5, true, Some((Side::Buy, 1)), None),
        (0, true, None, Some(4)),
        (3, false, Some((Side::Sell, 1)), None),
        (0, false, Some((Side::Sell, 4)), None),
    ] {
        let mut sim = Simulator::new();
        sim.seed(&print_at(0, dec(100), 0));
        if held > 0 {
            TradingVenue::submit(&mut sim, OrderIntent::market(Side::Buy, dec(held)));
            sim.on_trade(&print_at(1, dec(100), 1));
        }
        TradingVenue::submit(&mut sim, OrderIntent::limit(Side::Sell, dec(4), dec(105)));
        if told {
            let id = sim.orders()[0].id;
            TradingVenue::only_reduce(&mut sim, vec![id]);
        }
        let events = sim.on_trade(&print_at(2, dec(106), 2));
        let open = sim.position().map(|open| (open.side, open.quantity));
        let name = format!("held {held}, told {told}");
        assert_eq!(open, after.map(|(side, size)| (side, dec(size))), "{name}");
        let rests: Vec<_> = sim.orders().iter().map(|order| order.quantity).collect();
        assert_eq!(rests, Vec::from_iter(left.map(dec)), "{name}");
        let cancelled = |event: &VenueEvent| matches!(event, VenueEvent::Cancelled { .. });
        assert!(!events.iter().any(cancelled), "{name}");
        // Told so no more, it fills as any order does.
        TradingVenue::only_reduce(&mut sim, Vec::new());
        sim.on_trade(&print_at(3, dec(106), 3));
        assert!(sim.orders().is_empty(), "{name}");
    }
}

/// A market order that may only reduce waits for the next print with its rest.
#[test]
fn a_market_order_that_may_only_reduce_keeps_its_rest_waiting() {
    let mut sim = Simulator::new();
    sim.seed(&print_at(0, dec(100), 0));
    TradingVenue::submit(&mut sim, OrderIntent::market(Side::Buy, dec(3)));
    sim.on_trade(&print_at(1, dec(100), 1));
    TradingVenue::submit(&mut sim, OrderIntent::market(Side::Sell, dec(4)));
    let mut waits = Vec::new();
    TradingVenue::in_flight_entries(&sim, &mut waits);
    TradingVenue::only_reduce(&mut sim, waits.clone());
    sim.on_trade(&print_at(2, dec(100), 2));
    assert!(sim.position().is_none());
    let rest = TradingVenue::in_flight_entry(&sim, waits[0]).map(|order| order.quantity);
    assert_eq!(rest, Some(dec(1)));
    TradingVenue::cancel(&mut sim, waits[0]);
    sim.on_trade(&print_at(3, dec(100), 3));
    assert!(sim.position().is_none());
}
