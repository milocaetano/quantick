use super::*;
use quantick_trading::{Bracket, OrderId, RejectReason};

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

/// A print: id doubles as a readable timestamp (`ts = id * 1000`).
fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("test ids are small") * 1000,
        price: dec(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn seeded(price: i64) -> Simulator {
    let mut sim = Simulator::new();
    sim.seed(&print(0, price));
    sim
}

fn fills(events: &[VenueEvent]) -> Vec<Fill> {
    events
        .iter()
        .filter_map(|event| match event {
            VenueEvent::Filled(fill) => Some(*fill),
            _ => None,
        })
        .collect()
}

#[test]
fn market_fills_at_the_next_print_not_the_last_one() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    assert!(matches!(events.as_slice(), [VenueEvent::Placed(_)]));
    assert_eq!(sim.queued().len(), 1);

    let events = sim.on_trade(&print(1, 103));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(
        filled[0].price,
        dec(103),
        "fills at the next print, not the seeded 100"
    );
    assert_eq!(filled[0].quantity, dec(2));
    let position = sim.position().expect("position opened");
    assert_eq!(position.side, Side::Buy);
    assert_eq!(position.avg_price, dec(103));
    assert!(sim.queued().is_empty());
}

#[test]
fn nothing_places_before_the_first_print() {
    let mut sim = Simulator::new();
    let events = sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::NoMarketPrice)]
    );
}

#[test]
fn backfill_seed_never_fills() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
    });
    // More backfill arrives (say, paging older history) — no fill.
    sim.seed(&print(1, 90));
    assert!(sim.position().is_none());
    assert_eq!(sim.queued().len(), 1);
}

#[test]
fn limit_buy_rests_and_fills_at_its_own_price_even_on_a_gap() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: Decimal::ONE,
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    assert!(
        fills(&sim.on_trade(&print(1, 96))).is_empty(),
        "96 does not touch 95"
    );

    // The tape gaps through the level: the limit still fills at 95 —
    // the resting order was in the book at 95, not at the gap price.
    let events = sim.on_trade(&print(2, 93));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].price, dec(95));
    assert!(sim.orders().is_empty());
}

#[test]
fn marketable_limit_is_rejected_with_advice() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::LimitOnWrongSide(
            Side::Buy
        ))]
    );
}

/// The retest scenario the strategy kernel places: the market broke
/// below a region, a sell limit rests at the broken edge, and the
/// cancel-at level names the projected target below. Whichever the tape
/// reaches first decides the order's fate.
#[test]
fn a_print_through_the_cancel_at_level_removes_the_limit_unfilled() {
    // Market at 95 after a break: sell limit back up at 100 (the region
    // edge), cancelled if 88 (the target) trades first.
    let mut sim = seeded(95);
    sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: Some(dec(88)),
        flat_only: false,
    });
    // Prints between the two levels leave the order resting.
    assert!(sim.on_trade(&print(1, 94)).is_empty());
    assert_eq!(sim.orders().len(), 1);

    // The tape gaps through the target: the order goes, no fill.
    let events = sim.on_trade(&print(2, 87));
    assert!(
        matches!(
            events.as_slice(),
            [VenueEvent::Cancelled {
                reason: CancelReason::PriceTouched,
                ..
            }]
        ),
        "the target print cancels the resting limit: {events:?}"
    );
    assert!(sim.orders().is_empty());
    assert!(sim.position().is_none());
}

#[test]
fn the_retest_fill_still_wins_when_the_tape_returns_first() {
    let mut sim = seeded(95);
    sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::whole(Some(dec(104)), Some(dec(88))),
        cancel_at: Some(dec(88)),
        flat_only: false,
    });
    // The tape returns to the edge before reaching the target: a normal
    // limit fill at its own price, bracket armed, cancel-at forgotten.
    let events = sim.on_trade(&print(1, 100));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].price, dec(100));
    let position = sim.position().expect("short opened at the edge");
    assert_eq!(position.side, Side::Sell);
    assert_eq!(position.take_profit, Some(dec(88)));

    // The later target print is now the position's take profit, not a
    // cancel of anything.
    let events = sim.on_trade(&print(2, 88));
    assert_eq!(fills(&events).len(), 1);
    assert!(sim.position().is_none());
}

/// Mirrored for a buy: the limit rests below, the cancel-at sits above.
#[test]
fn a_buy_retest_limit_cancels_upward_and_fills_downward() {
    let mut sim = seeded(105);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: Some(dec(112)),
        flat_only: false,
    });
    let events = sim.on_trade(&print(1, 112));
    assert!(
        matches!(
            events.as_slice(),
            [VenueEvent::Cancelled {
                reason: CancelReason::PriceTouched,
                ..
            }]
        ),
        "the upward target print cancels the buy limit: {events:?}"
    );

    let mut sim = seeded(105);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: Some(dec(112)),
        flat_only: false,
    });
    let events = sim.on_trade(&print(1, 100));
    assert_eq!(fills(&events).len(), 1, "the retest fills as usual");
}

/// A flat-only order's moment arriving over an open position stands the
/// order down instead of filling it — the position a human opened while
/// the order rested is never traded against, closed, or re-bracketed.
#[test]
fn a_flat_only_limit_stands_down_when_its_moment_finds_a_position() {
    let mut sim = seeded(95);
    sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::whole(Some(dec(104)), Some(dec(88))),
        cancel_at: Some(dec(88)),
        flat_only: true,
    });
    // A human buys at market while the order rests.
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 96));
    assert_eq!(sim.position().expect("manual long").quantity, dec(2));

    // The tape returns to the edge: the flat-only order stands down —
    // no fill, and the human's position is untouched.
    let events = sim.on_trade(&print(2, 100));
    assert!(
        matches!(
            events.as_slice(),
            [VenueEvent::Cancelled {
                reason: CancelReason::AccountOccupied,
                ..
            }]
        ),
        "the occupied account cancels the flat-only order: {events:?}"
    );
    let position = sim.position().expect("the human's long survives");
    assert_eq!(position.side, Side::Buy);
    assert_eq!(position.quantity, dec(2));
    assert_eq!(position.stop_loss, None, "their bracket is untouched");
    assert!(sim.orders().is_empty());
}

/// The stand-down judges the *fill moment*, not history: a position
/// that opened and closed while the order rested changes nothing.
#[test]
fn a_position_that_closed_before_the_moment_does_not_stand_the_order_down() {
    let mut sim = seeded(95);
    sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: true,
    });
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 96));
    sim.apply(Command::ClosePosition);
    sim.on_trade(&print(2, 97));
    assert!(sim.position().is_none(), "the round trip closed");

    let events = sim.on_trade(&print(3, 100));
    assert_eq!(fills(&events).len(), 1, "flat again, the order fills");
    assert_eq!(sim.position().expect("short opened").side, Side::Sell);
}

/// A cancel-at level on the fill side of the market would cancel
/// instantly (or race its own fill) — refused with advice, like every
/// other level the simulator cannot honestly hold.
#[test]
fn a_cancel_at_on_the_wrong_side_is_rejected_whole() {
    let mut sim = seeded(95);
    let events = sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: Some(dec(97)),
        flat_only: false,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::CancelAtOnWrongSide(
            Side::Sell
        ))],
        "a sell's cancel-at above the market is refused"
    );
    assert!(sim.orders().is_empty());

    let events = sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: dec(100),
        bracket: Bracket::none(),
        cancel_at: Some(Decimal::ZERO),
        flat_only: false,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)],
        "a non-positive cancel-at is refused"
    );
}

#[test]
fn stop_entry_fills_at_the_print_so_a_gap_fills_worse() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceStop {
        side: Side::Buy,
        quantity: Decimal::ONE,
        trigger: dec(105),
        bracket: Bracket::none(),
    });
    // Gap over the trigger: the stop fills at the print's 108, not at
    // the trigger's 105 — a stop chases, it does not rest.
    let events = sim.on_trade(&print(1, 108));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].price, dec(108));
}

#[test]
fn stop_on_the_wrong_side_is_rejected() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::PlaceStop {
        side: Side::Buy,
        quantity: Decimal::ONE,
        trigger: dec(99),
        bracket: Bracket::none(),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::StopOnWrongSide(
            Side::Buy
        ))]
    );
}

#[test]
fn bracket_attaches_on_fill_and_the_stop_exits_at_the_print() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(3),
        bracket: Bracket::whole(Some(dec(97)), Some(dec(110))),
    });
    sim.on_trade(&print(1, 100));
    let position = sim.position().expect("opened");
    assert_eq!(position.stop_loss, Some(dec(97)));
    assert_eq!(position.take_profit, Some(dec(110)));

    // Gap through the stop: exits at the print's 95, honestly worse.
    let events = sim.on_trade(&print(2, 95));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].price, dec(95));
    assert_eq!(filled[0].role, FillRole::StopLoss);
    let closed = sim.closed_trades().last().expect("round trip recorded");
    assert_eq!(closed.exit_reason, ExitReason::StopLoss);
    assert_eq!(closed.pnl_points, dec(-15), "(95 - 100) × 3");
    assert!(sim.position().is_none());
}

#[test]
fn a_target_outrun_by_the_fill_is_dropped_and_reported() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::whole(None, Some(dec(101))),
    });
    // The tape outruns the target before the fill: entry lands at 102,
    // above the 101 target that validated fine against the 100 mark.
    let events = sim.on_trade(&print(1, 102));
    assert!(
        events.iter().any(|event| matches!(
            event,
            VenueEvent::BracketDropped {
                reason: RejectReason::TakeProfitOnWrongSide(Side::Buy)
            }
        )),
        "the drop is reported, never silent"
    );
    let position = sim.position().expect("opened without the target");
    assert_eq!(position.take_profit, None);
    // The next print must not exit at a "take profit" below the entry.
    let events = sim.on_trade(&print(2, 102));
    assert!(fills(&events).is_empty(), "no lying take_profit exit");
}

#[test]
fn a_stop_that_survives_the_gap_is_kept() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceStop {
        side: Side::Buy,
        quantity: Decimal::ONE,
        trigger: dec(105),
        bracket: Bracket::whole(Some(dec(104)), None),
    });
    // Gap to 108: the fill is worse than the trigger, but 104 still
    // protects a long entered at 108 — kept, not dropped.
    sim.on_trade(&print(1, 108));
    assert_eq!(sim.position().expect("long").stop_loss, Some(dec(104)));
}

#[test]
fn take_profit_fills_at_its_own_price() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::whole(None, Some(dec(110))),
    });
    sim.on_trade(&print(1, 100));
    // Gap above the target: a resting limit fills at 110, not 115.
    let events = sim.on_trade(&print(2, 115));
    let filled = fills(&events);
    assert_eq!(filled[0].price, dec(110));
    assert_eq!(filled[0].role, FillRole::TakeProfit);
}

#[test]
fn the_entry_print_never_triggers_its_own_bracket() {
    let mut sim = seeded(100);
    // A tight stop right under the fill price…
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ONE,
        bracket: Bracket::whole(Some(dec(99)), None),
    });
    // …fills at 99: at or below the stop, but on the same print.
    let events = sim.on_trade(&print(1, 99));
    assert_eq!(fills(&events).len(), 1, "entry only");
    assert!(
        sim.position().is_some(),
        "not stopped out by its own entry print"
    );
    // The next print at the stop level does exit.
    let events = sim.on_trade(&print(2, 99));
    assert_eq!(fills(&events)[0].role, FillRole::StopLoss);
}

#[test]
fn averaging_in_moves_the_average_price() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(2, 104));
    let position = sim.position().expect("still long");
    assert_eq!(position.quantity, dec(2));
    assert_eq!(position.avg_price, dec(102));
}

#[test]
fn reversal_closes_the_position_and_opens_the_remainder() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    // Sell 5 while long 2: closes 2, opens short 3.
    sim.apply(Command::PlaceMarket {
        side: Side::Sell,
        quantity: dec(5),
        bracket: Bracket::none(),
    });
    let events = sim.on_trade(&print(2, 106));
    let closed = sim
        .closed_trades()
        .last()
        .expect("reversal closed the long");
    assert_eq!(closed.exit_reason, ExitReason::Reversal);
    assert_eq!(closed.quantity, dec(2));
    assert_eq!(closed.pnl_points, dec(12), "(106 - 100) × 2");
    let position = sim.position().expect("remainder opened");
    assert_eq!(position.side, Side::Sell);
    assert_eq!(position.quantity, dec(3));
    assert_eq!(position.avg_price, dec(106));
    assert_eq!(fills(&events).len(), 1, "one execution covers both legs");
}

#[test]
fn partial_close_keeps_the_position_and_its_average() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(5),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::PlaceMarket {
        side: Side::Sell,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(2, 103));
    let position = sim.position().expect("3 remain");
    assert_eq!(position.side, Side::Buy);
    assert_eq!(position.quantity, dec(3));
    assert_eq!(position.avg_price, dec(100));
    assert_eq!(
        sim.closed_trades()
            .last()
            .expect("partial recorded")
            .quantity,
        dec(2)
    );
}

#[test]
fn close_position_fills_at_the_next_print() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    assert!(sim.apply(Command::ClosePosition).is_empty());
    let events = sim.on_trade(&print(2, 101));
    assert_eq!(fills(&events)[0].role, FillRole::Close);
    assert_eq!(
        sim.closed_trades().last().expect("closed").exit_reason,
        ExitReason::Manual
    );
    assert!(sim.position().is_none());
}

#[test]
fn a_close_dissolves_when_the_stop_got_there_first() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::whole(Some(dec(98)), None),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::ClosePosition);
    // The same print hits the stop; the queued close then finds nothing
    // and dissolves instead of opening a phantom short.
    let events = sim.on_trade(&print(2, 97));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].role, FillRole::StopLoss);
    assert!(sim.position().is_none());
    assert_eq!(sim.closed_trades().len(), 1);
}

#[test]
fn flatten_cancels_everything_and_closes_at_the_next_print() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    let events = sim.apply(Command::Flatten);
    assert!(
        matches!(
            events.as_slice(),
            [VenueEvent::Cancelled {
                reason: CancelReason::Flatten,
                ..
            }]
        ),
        "the resting limit is swept"
    );
    let events = sim.on_trade(&print(2, 102));
    assert_eq!(fills(&events)[0].role, FillRole::Close);
    assert!(sim.position().is_none());
    assert!(sim.orders().is_empty());
}

#[test]
fn set_bracket_validates_against_the_mark() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    let events = sim.apply(Command::SetBracket {
        stop_loss: Some(dec(101)),
        take_profit: None,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::StopLossOnWrongSide(
            Side::Buy
        ))]
    );

    let events = sim.apply(Command::SetBracket {
        stop_loss: Some(dec(96)),
        take_profit: Some(dec(107)),
    });
    assert_eq!(
        events,
        vec![VenueEvent::BracketSet {
            stop_loss: Some(dec(96)),
            take_profit: Some(dec(107))
        }]
    );
    let position = sim.position().expect("long");
    assert_eq!(position.stop_loss, Some(dec(96)));
    assert_eq!(position.take_profit, Some(dec(107)));
}

#[test]
fn a_breakeven_stop_is_legal_once_the_market_moved_up() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.on_trade(&print(2, 106));
    // Stop above the entry (locking profit in) but below the mark.
    let events = sim.apply(Command::SetBracket {
        stop_loss: Some(dec(103)),
        take_profit: None,
    });
    assert!(matches!(events.as_slice(), [VenueEvent::BracketSet { .. }]));
    let events = sim.on_trade(&print(3, 103));
    assert_eq!(
        sim.closed_trades().last().expect("stopped").pnl_points,
        dec(3)
    );
    assert_eq!(fills(&events)[0].role, FillRole::StopLoss);
}

#[test]
fn modify_and_cancel_address_only_pending_orders() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    let id = sim.orders()[0].id;
    let events = sim.apply(Command::ModifyOrder { id, price: dec(93) });
    assert!(
        matches!(events.as_slice(), [VenueEvent::Updated(order)] if order.price == Some(dec(93)))
    );

    let events = sim.apply(Command::CancelOrder { id });
    assert!(matches!(
        events.as_slice(),
        [VenueEvent::Cancelled {
            reason: CancelReason::User,
            ..
        }]
    ));
    assert!(sim.orders().is_empty());

    let events = sim.apply(Command::CancelOrder { id });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))]
    );
}

/// The whole point of a bracket on a *working* order: the trader draws
/// the stop and the target while the entry is still waiting, and the
/// position opens already protected — no window between the fill and
/// the hand that would have placed them.
#[test]
fn a_bracket_set_on_a_resting_limit_arms_the_position_on_fill() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    let id = sim.orders()[0].id;

    let events = sim.apply(Command::SetOrderBracket {
        id,
        bracket: Bracket::whole(Some(dec(90)), Some(dec(110))),
    });
    assert!(matches!(
        events.as_slice(),
        [VenueEvent::Updated(order)]
            if order.bracket
                == Bracket::whole(Some(dec(90)), Some(dec(110)))
    ));

    // The tape reaches the limit; the position it opens wears both legs.
    sim.on_trade(&print(1, 95));
    let position = sim.position().expect("the limit filled");
    assert_eq!(position.stop_loss, Some(dec(90)));
    assert_eq!(position.take_profit, Some(dec(110)));

    // And they are live, not decorative.
    let events = sim.on_trade(&print(2, 110));
    assert_eq!(fills(&events)[0].role, FillRole::TakeProfit);
}

/// The reference is the order's own resting price, never the mark. At
/// mark 100 a stop of 96 is below the market and would pass a
/// mark-based check; against the buy limit resting at 95 it sits on the
/// *profit* side and is refused.
#[test]
fn a_working_order_bracket_is_judged_against_the_orders_own_price() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    let id = sim.orders()[0].id;

    let events = sim.apply(Command::SetOrderBracket {
        id,
        bracket: Bracket::whole(Some(dec(96)), None),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::StopLossOnWrongSide(
            Side::Buy
        ))]
    );
    // Refused means unchanged, not partially applied.
    assert_eq!(sim.orders()[0].bracket, Bracket::none());
}

/// `None` clears a leg, and the order keeps the other one — the same
/// wholesale replacement `SetBracket` performs on a position.
#[test]
fn setting_a_working_order_bracket_replaces_both_legs_wholesale() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceStop {
        side: Side::Sell,
        quantity: dec(1),
        trigger: dec(95),
        bracket: Bracket::whole(Some(dec(99)), Some(dec(90))),
    });
    let id = sim.orders()[0].id;

    sim.apply(Command::SetOrderBracket {
        id,
        bracket: Bracket::whole(None, Some(dec(88))),
    });
    assert_eq!(sim.orders()[0].bracket, Bracket::whole(None, Some(dec(88))));
}

/// An id that never rested — a filled, cancelled or market order — is
/// reported, never silently ignored.
#[test]
fn bracketing_an_unknown_order_is_rejected() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::SetOrderBracket {
        id: OrderId(42),
        bracket: Bracket::whole(Some(dec(90)), None),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::UnknownOrder(OrderId(
            42
        )))]
    );
}

#[test]
fn modifying_a_limit_through_the_market_is_rejected() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    let id = sim.orders()[0].id;
    let events = sim.apply(Command::ModifyOrder {
        id,
        price: dec(102),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::LimitOnWrongSide(
            Side::Buy
        ))]
    );
    assert_eq!(
        sim.orders()[0].price,
        Some(dec(95)),
        "the order is untouched"
    );
}

#[test]
fn reset_flattens_at_the_mark_and_keeps_the_history() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(1),
        price: dec(90),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    sim.on_trade(&print(2, 104));

    let events = sim.reset();
    assert!(
        matches!(
            events.first(),
            Some(VenueEvent::Cancelled {
                reason: CancelReason::Reset,
                ..
            })
        ),
        "pending orders are swept"
    );
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].role, FillRole::Reset);
    assert_eq!(filled[0].price, dec(104), "flattened at the last mark");
    let closed = sim.closed_trades().last().expect("reset closes the trade");
    assert_eq!(closed.exit_reason, ExitReason::Reset);
    assert_eq!(closed.pnl_points, dec(8), "(104 - 100) × 2");
    assert!(sim.position().is_none());
    assert_eq!(sim.mark_price(), None, "the old timeline's mark is gone");
    assert_eq!(sim.realized_points(), dec(8), "history survives the reset");
}

#[test]
fn quantity_and_price_must_be_positive() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: Decimal::ZERO,
        bracket: Bracket::none(),
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::QuantityNotPositive)]
    );
    let events = sim.apply(Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: Decimal::ZERO,
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)]
    );
}

#[test]
fn close_partial_keeps_the_remainder_and_its_average() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(5),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    assert!(
        sim.apply(Command::ClosePartial { quantity: dec(2) })
            .is_empty()
    );

    let events = sim.on_trade(&print(2, 103));
    let filled = fills(&events);
    assert_eq!(filled.len(), 1);
    assert_eq!(filled[0].role, FillRole::Close);
    assert_eq!(filled[0].quantity, dec(2));
    let closed = sim.closed_trades().last().expect("partial recorded");
    assert_eq!(closed.quantity, dec(2));
    assert_eq!(closed.pnl_points, dec(6), "(103 - 100) × 2");
    assert_eq!(closed.exit_reason, ExitReason::Manual);
    let position = sim.position().expect("3 remain");
    assert_eq!(position.quantity, dec(3));
    assert_eq!(position.avg_price, dec(100), "the average is untouched");
    assert_eq!(position.opened_ms, 1000, "so is the opening time");
    assert_eq!(sim.realized_points(), dec(6));
}

#[test]
fn close_partial_clamps_to_the_open_quantity_and_never_reverses() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::ClosePartial { quantity: dec(5) });
    let events = sim.on_trade(&print(2, 101));
    assert_eq!(
        fills(&events)[0].quantity,
        dec(2),
        "clamped to what is open"
    );
    assert!(
        sim.position().is_none(),
        "closed, not reversed into a short"
    );
    assert_eq!(sim.closed_trades().last().expect("closed").quantity, dec(2));
}

#[test]
fn close_partial_dissolves_when_a_bracket_got_there_first() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::whole(Some(dec(98)), None),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::ClosePartial { quantity: dec(1) });
    let events = sim.on_trade(&print(2, 97));
    let filled = fills(&events);
    assert_eq!(
        filled.len(),
        1,
        "the stop exit only — the partial dissolved"
    );
    assert_eq!(filled[0].role, FillRole::StopLoss);
    assert_eq!(sim.closed_trades().len(), 1);
}

#[test]
fn close_partial_needs_a_position_and_a_positive_quantity() {
    let mut sim = seeded(100);
    let events = sim.apply(Command::ClosePartial { quantity: dec(1) });
    assert_eq!(events, vec![VenueEvent::Rejected(RejectReason::NoPosition)]);

    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    let events = sim.apply(Command::ClosePartial {
        quantity: Decimal::ZERO,
    });
    assert_eq!(
        events,
        vec![VenueEvent::Rejected(RejectReason::QuantityNotPositive)]
    );
}

#[test]
fn excursions_and_agg_ids_come_from_the_tape() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.on_trade(&print(2, 96));
    sim.on_trade(&print(3, 104));
    sim.apply(Command::ClosePosition);
    sim.on_trade(&print(4, 103));
    let closed = sim.closed_trades().last().expect("closed");
    assert_eq!(closed.entry_agg_id, Some(1), "the print that opened it");
    assert_eq!(closed.exit_agg_id, Some(4), "the print that closed it");
    assert_eq!(closed.mae_points, Some(dec(4)), "worst mark was 96");
    assert_eq!(closed.mfe_points, Some(dec(4)), "best mark was 104");
}

#[test]
fn a_stop_gap_counts_toward_the_adverse_excursion() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::whole(Some(dec(98)), None),
    });
    sim.on_trade(&print(1, 100));
    sim.on_trade(&print(2, 95));
    let closed = sim.closed_trades().last().expect("stopped");
    assert_eq!(
        closed.mae_points,
        Some(dec(5)),
        "the gap fill at 95 is part of the excursion"
    );
    assert_eq!(closed.mfe_points, Some(dec(0)));
    assert_eq!(closed.exit_agg_id, Some(2));
}

#[test]
fn averaging_in_measures_excursions_against_the_final_average() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(2, 104));
    sim.apply(Command::ClosePosition);
    sim.on_trade(&print(3, 104));
    let closed = sim.closed_trades().last().expect("closed");
    assert_eq!(closed.entry_price, dec(102), "the volume-weighted average");
    assert_eq!(closed.entry_agg_id, Some(1), "the print that opened it");
    assert_eq!(
        closed.mae_points,
        Some(dec(4)),
        "(102 - 100) per unit against the final average, × 2"
    );
    assert_eq!(closed.mfe_points, Some(dec(4)));
}

#[test]
fn reset_stamps_the_mark_as_the_exit_print() {
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(2),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.on_trade(&print(2, 104));
    sim.reset();
    let closed = sim.closed_trades().last().expect("reset closes");
    assert_eq!(closed.entry_agg_id, Some(1));
    assert_eq!(closed.exit_agg_id, Some(2), "the mark it flattened at");
    assert_eq!(closed.mae_points, Some(dec(0)));
    assert_eq!(closed.mfe_points, Some(dec(8)), "(104 - 100) × 2");
}

/// The determinism contract, exercised end to end: one fixed tape, one
/// fixed command script, run twice from scratch — every event and every
/// closed trade must match. Mirrors `engine::golden`'s double-run idea.
#[test]
fn same_tape_and_commands_produce_identical_output() {
    fn run() -> (Vec<String>, Vec<ClosedTrade>, Decimal) {
        let tape = [
            print(1, 100),
            print(2, 98),
            print(3, 95),
            print(4, 99),
            print(5, 104),
            print(6, 101),
            print(7, 108),
        ];
        let mut sim = Simulator::new();
        sim.seed(&print(0, 100));
        let mut log = Vec::new();
        for trade in &tape {
            if trade.agg_id == 1 {
                for event in sim.apply(Command::PlaceLimit {
                    side: Side::Buy,
                    quantity: dec(2),
                    price: dec(96),
                    bracket: Bracket::whole(Some(dec(90)), Some(dec(104))),
                    cancel_at: None,
                    flat_only: false,
                }) {
                    log.push(format!("{event:?}"));
                }
            }
            if trade.agg_id == 6 {
                for event in sim.apply(Command::PlaceStop {
                    side: Side::Buy,
                    quantity: dec(1),
                    trigger: dec(106),
                    bracket: Bracket::none(),
                }) {
                    log.push(format!("{event:?}"));
                }
            }
            for event in sim.on_trade(trade) {
                log.push(format!("{event:?}"));
            }
        }
        (log, sim.closed_trades().to_vec(), sim.realized_points())
    }
    let first = run();
    let second = run();
    assert_eq!(
        first, second,
        "a paper trade must be replayable to the letter"
    );
    assert!(!first.0.is_empty(), "the script actually traded");
}

#[test]
fn a_position_and_its_round_trips_are_whoever_placed_its_opening_order() {
    let agent = TradeOrigin::Agent("claude".to_owned());
    let mut sim = seeded(100);
    sim.set_origin(agent.clone());
    sim.apply(Command::PlaceLimit {
        side: Side::Buy,
        quantity: dec(2),
        price: dec(95),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: false,
    });
    // The agent's order rests past the call that placed it.
    sim.set_origin(TradeOrigin::Trader);
    assert_eq!(sim.orders()[0].origin, Some(agent.clone()));
    sim.on_trade(&print(1, 95));
    let held = sim.position().and_then(|position| position.origin.clone());
    assert_eq!(held, Some(agent.clone()));
    // The trader's partial close leaves it the agent's; the trader's
    // reversal closes the rest and opens the trader's own.
    sim.apply(Command::ClosePartial { quantity: dec(1) });
    sim.on_trade(&print(2, 97));
    sim.apply(Command::PlaceMarket {
        side: Side::Sell,
        quantity: dec(3),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(3, 98));
    sim.apply(Command::ClosePosition);
    sim.on_trade(&print(4, 96));
    let origins: Vec<_> = (sim.closed_trades().iter())
        .map(|trade| trade.origin.clone())
        .collect();
    let trader = Some(TradeOrigin::Trader);
    assert_eq!(origins, [Some(agent.clone()), Some(agent), trader]);
}

#[test]
fn a_halted_simulator_refuses_entries_and_loosened_stops_and_books_its_close_as_the_kill_switchs() {
    use quantick_trading::{ExitReason, TradingVenue};
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::SetBracket {
        stop_loss: Some(dec(95)),
        take_profit: None,
    });
    sim.halt();
    let kill = vec![VenueEvent::Rejected(RejectReason::KillHalted)];
    let bracketed = Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::whole(Some(dec(90)), Some(dec(110))),
    };
    assert_eq!(sim.apply(bracketed), kill);
    let loosen = Command::SetBracket {
        stop_loss: Some(dec(94)),
        take_profit: None,
    };
    assert_eq!(sim.apply(loosen), kill);
    // Cleared before the print: the close it queued is still its own.
    sim.resume();
    sim.on_trade(&print(2, 98));
    let reasons: Vec<_> = sim
        .closed_trades()
        .iter()
        .map(|trade| trade.exit_reason)
        .collect();
    assert_eq!(reasons, [ExitReason::KillSwitch]);
}

#[test]
fn a_close_queued_by_hand_before_a_halt_stays_manual() {
    use quantick_trading::{ExitReason, TradingVenue};
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.apply(Command::ClosePosition);
    sim.halt();
    sim.on_trade(&print(2, 98));
    let reasons: Vec<_> = sim
        .closed_trades()
        .iter()
        .map(|trade| trade.exit_reason)
        .collect();
    assert_eq!(reasons, [ExitReason::Manual]);
}

#[test]
fn a_second_halt_before_the_print_keeps_every_queued_close_the_kill_switchs() {
    use quantick_trading::{ExitReason, TradingVenue};
    let mut sim = seeded(100);
    sim.apply(Command::PlaceMarket {
        side: Side::Buy,
        quantity: dec(1),
        bracket: Bracket::none(),
    });
    sim.on_trade(&print(1, 100));
    sim.halt();
    sim.halt();
    let manual =
        (sim.queue.iter()).any(|action| matches!(action, QueuedAction::Close(ExitReason::Manual)));
    assert!(!manual, "{:?}", sim.queue);
}
