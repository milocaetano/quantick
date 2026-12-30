//! Moving an order: one message for each, the old price until a report shows the new
//! one, and never a second try.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{CHANGE_PENDING, FLATTEN_RUNS, LINK_DOWN, NOT_CONFIRMED};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    OrderPlace, OrderReport, OrderRole, OrderStatus, PluginToHostMsg, ProtectPlace,
};
use quantick_trading::{
    Bracket, OrderId, OrderIntent, RejectReason, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

use crate::protect::{
    STOP, TARGET, TICK, both, entered, held, holding, leg, protected, set_levels,
};
use crate::rig::{
    LOGIN, OFFSET, PRICE, Rig, account, blocked, broker_link, dec, position, report, said,
};

const AT: i64 = PRICE - 50;
const TO: i64 = PRICE - 75;

/// A buy limit of 2 at [`AT`] that the broker holds.
fn resting() -> (Rig, OrderId, OrderPlace) {
    let mut rig = holding(0);
    let (id, sent) = rig.submit(OrderIntent::limit(Side::Buy, dec(2), dec(AT)));
    rig.order(report(&sent, OrderStatus::Working, 0));
    (rig, id, sent)
}

fn at(sent: &OrderPlace, price: i64) -> OrderReport {
    OrderReport {
        price: Some(dec(price)),
        ..report(sent, OrderStatus::Working, 0)
    }
}

fn amend(rig: &mut Rig, id: OrderId, price: i64) -> Vec<VenueEvent> {
    rig.press(|core| core.amend_price(id, dec(price)))
}

fn shown(rig: &Rig) -> Option<Decimal> {
    rig.core.working_orders()[0].price
}

fn stop_at(set: &ProtectPlace, stop: i64) -> OrderReport {
    OrderReport {
        stop_price: Some(dec(stop)),
        price: Some(dec(stop - TICK * i64::from(OFFSET))),
        ..leg(set, OrderRole::Stop, OrderStatus::Working, 0)
    }
}

fn levels(stop: i64, target: i64) -> Bracket {
    Bracket::whole(Some(dec(stop)), Some(dec(target)))
}

fn unclear(events: &[VenueEvent], request: VenueRequest) -> usize {
    let of = |event: &&VenueEvent| {
        matches!(event, VenueEvent::Notice(VenueNotice::OutcomeUnknown { request: of, .. })
            if *of == request)
    };
    events.iter().filter(of).count()
}

#[test]
fn a_limit_moves_once_and_shows_the_new_price_only_when_it_is_reported() {
    let (mut rig, id, sent) = resting();
    assert!(amend(&mut rig, id, TO).is_empty());
    let (request, tag, prices) = rig.amends().pop().unwrap();
    assert_eq!(
        (tag, prices),
        (sent.id.clone(), [Some(dec(TO)), None, None])
    );
    assert_eq!(blocked(&amend(&mut rig, id, AT)), Some(CHANGE_PENDING));
    rig.result(request, None);
    assert_eq!(shown(&rig), Some(dec(AT)), "accepted is not reported");
    assert_eq!(blocked(&amend(&mut rig, id, AT)), Some(CHANGE_PENDING));
    // A report of the time before says nothing of it.
    rig.order(at(&sent, AT));
    assert_eq!(blocked(&amend(&mut rig, id, AT)), Some(CHANGE_PENDING));
    let events = rig.order(at(&sent, TO));
    assert!(
        matches!(events.as_slice(), [VenueEvent::Updated(order)] if order.price == Some(dec(TO)) && order.quantity == dec(2)),
        "{events:?}"
    );
    assert_eq!(shown(&rig), Some(dec(TO)));
    assert_eq!(rig.amends().len(), 1);
    amend(&mut rig, id, AT);
    assert_eq!(rig.amends().len(), 2, "it may move again");
}

#[test]
fn a_stop_moves_with_its_limit_and_a_target_alone() {
    let (mut rig, set) = protected(2, both());
    let ids = [set.stop_id.clone().unwrap(), set.target_id.clone().unwrap()];
    assert!(set_levels(&mut rig, levels(STOP + 25, TARGET)).is_empty());
    let limit = STOP + 25 - TICK * i64::from(OFFSET);
    let (request, tag, prices) = rig.amends().pop().unwrap();
    assert_eq!(tag, ids[0]);
    assert_eq!(prices, [None, Some(dec(STOP + 25)), Some(dec(limit))]);
    // The other one of the pair does not wait for it.
    assert!(set_levels(&mut rig, levels(STOP, TARGET + 50)).is_empty());
    let (_, tag, prices) = rig.amends().pop().unwrap();
    assert_eq!(
        (tag, prices),
        (ids[1].clone(), [Some(dec(TARGET + 50)), None, None])
    );
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
    rig.result(request, None);
    rig.order(stop_at(&set, STOP + 25));
    assert_eq!(held(&rig), (Some(STOP + 25), Some(TARGET)));
    assert_eq!((rig.amends().len(), rig.cancels().len()), (2, 0));
    // A set of another size is sent at the level it was moved to.
    rig.say(PluginToHostMsg::PositionReport(position(3)));
    rig.next_snapshot_of(
        &[
            stop_at(&set, STOP + 25),
            leg(&set, OrderRole::Target, OrderStatus::Working, 0),
        ],
        3,
    );
    for role in [OrderRole::Target, OrderRole::Stop] {
        rig.order(leg(&set, role, OrderStatus::Cancelled, 0));
    }
    let next = rig.sets().pop().unwrap();
    assert_eq!(
        (next.quantity, next.stop_price),
        (dec(3), Some(dec(STOP + 25)))
    );
}

/// The lock judged the price of the hand, so a stop only ever moves nearer.
#[test]
fn a_price_between_two_steps_goes_to_one_and_settles_there() {
    let (mut rig, id, sent) = resting();
    assert!(amend(&mut rig, id, AT + 2).is_empty());
    assert!(rig.amends().is_empty(), "it is there already");
    amend(&mut rig, id, TO - 2);
    assert_eq!(rig.amends()[0].2, [Some(dec(TO)), None, None]);
    rig.order(at(&sent, TO));
    amend(&mut rig, id, AT);
    assert_eq!(rig.amends().len(), 2, "the report settled the first");
    let (_, sent) = rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(AT + 1)));
    assert_eq!(sent.price, Some(dec(AT)));

    for (side, sign) in [(Side::Buy, 1), (Side::Sell, -1)] {
        let mut rig = holding(2 * sign);
        let level = |points: i64| dec(PRICE + sign * points);
        let raw = Bracket::whole(Some(level(-98)), Some(level(196)));
        set_levels(&mut rig, raw);
        let set = rig.sets().pop().unwrap();
        let sent = (set.stop_price, set.target_price);
        assert_eq!(sent, (Some(level(-95)), Some(level(200))), "{side:?}");
        for role in [OrderRole::Stop, OrderRole::Target] {
            rig.order(leg(&set, role, OrderStatus::Working, 0));
        }
        let raw = Bracket::whole(Some(level(-121)), Some(level(200)));
        assert!(set_levels(&mut rig, raw).is_empty());
        let moved = rig.amends().pop().unwrap().2[1];
        assert_eq!(moved, Some(level(-120)), "{side:?}");
        assert_eq!(rig.amends().len(), 1, "the target stays");
    }
}

#[test]
fn a_refused_change_says_why_and_leaves_the_old_price() {
    let (mut rig, id, _) = resting();
    amend(&mut rig, id, TO);
    let request = rig.amends()[0].0;
    let events = rig.result(request, Some("Price outside the band."));
    let [VenueEvent::Rejected(reason)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(
        reason.to_string(),
        "the broker bridge refused: Price outside the band."
    );
    assert_eq!(shown(&rig), Some(dec(AT)));

    let (mut rig, _) = protected(2, both());
    set_levels(&mut rig, levels(STOP - 25, TARGET));
    let request = rig.amends()[0].0;
    rig.result(request, Some("no"));
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
    assert_eq!((rig.amends().len(), rig.cancels().len()), (1, 0));
}

#[test]
fn an_unanswered_change_is_said_once_and_the_next_report_decides() {
    for price in [AT, TO] {
        let (mut rig, id, sent) = resting();
        amend(&mut rig, id, TO);
        let events = rig.wait_out();
        assert_eq!(unclear(&events, VenueRequest::Modify), 1, "{events:?}");
        assert_eq!(shown(&rig), Some(dec(AT)));
        assert_eq!(blocked(&amend(&mut rig, id, TO)), Some(CHANGE_PENDING));
        let asked = rig.asked().len();
        let events = rig.after(1_000);
        assert_eq!(unclear(&events, VenueRequest::Modify), 0, "said once");
        assert!(rig.asked().len() > asked, "the state is asked for");
        rig.order(at(&sent, price));
        assert_eq!(shown(&rig), Some(dec(price)));
        assert_eq!((rig.amends().len(), rig.cancels().len()), (1, 0));
        assert_eq!(rig.placed().len(), 1);
    }
    let (mut rig, _) = protected(2, both());
    set_levels(&mut rig, levels(STOP + 25, TARGET));
    let events = rig.wait_out();
    assert_eq!(unclear(&events, VenueRequest::Stops), 1);
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
}

#[test]
fn a_change_that_may_not_go_sends_nothing() {
    let (mut rig, id, _) = resting();
    let other = OrderId(99);
    assert_eq!(
        amend(&mut rig, other, TO),
        [VenueEvent::Rejected(RejectReason::UnknownOrder(other))]
    );
    rig.say(broker_link(false));
    assert_eq!(blocked(&amend(&mut rig, id, TO)), Some(LINK_DOWN));

    let mut rig = holding(0);
    let (id, _) = rig.submit(OrderIntent::limit(Side::Buy, dec(2), dec(AT)));
    assert_eq!(blocked(&amend(&mut rig, id, TO)), Some(NOT_CONFIRMED));
    assert!(rig.amends().is_empty());

    let (mut rig, id, _) = resting();
    rig.press(|core| core.flatten());
    assert_eq!(blocked(&amend(&mut rig, id, TO)), Some(FLATTEN_RUNS));
    assert!(rig.amends().is_empty());
}

/// As on every broker venue: a latched kill switch lets a stop only tighten.
#[test]
fn a_latched_kill_switch_moves_no_entry_and_loosens_no_stop() {
    let halted = [VenueEvent::Rejected(RejectReason::KillHalted)];
    let (mut rig, id, _) = resting();
    rig.core.hold_halt(&[]);
    assert_eq!(amend(&mut rig, id, TO), halted);
    assert!(rig.amends().is_empty());

    let (mut rig, _) = protected(2, both());
    rig.core.hold_halt(&[]);
    assert_eq!(set_levels(&mut rig, levels(STOP - 25, TARGET)), halted);
    assert!(rig.amends().is_empty());
    assert!(set_levels(&mut rig, levels(STOP + 25, TARGET)).is_empty());
    assert_eq!(rig.amends().len(), 1);
}

#[test]
fn a_change_the_session_took_with_it_is_settled_by_the_next_one() {
    let (mut rig, id, sent) = resting();
    amend(&mut rig, id, TO);
    let events = rig.hear(ExecEvent::Disconnected);
    assert_eq!(unclear(&events, VenueRequest::Modify), 1);
    rig.reconnect(0, LOGIN);
    let events = rig.next_snapshot_of(&[at(&sent, TO)], 0);
    assert_eq!(
        said(&events, |said| matches!(
            said,
            VenueNotice::OutcomeUnknown { .. }
        )),
        0
    );
    assert_eq!((shown(&rig), rig.amends().len()), (Some(dec(TO)), 1));
}

#[test]
fn a_stop_moves_while_its_target_is_not_shown_yet() {
    let (mut rig, set) = entered(2, both());
    rig.order(leg(&set, OrderRole::Stop, OrderStatus::Working, 0));
    rig.order(leg(&set, OrderRole::Target, OrderStatus::Queued, 0));
    assert_eq!(held(&rig), (Some(STOP), None));
    let alone = Bracket::whole(Some(dec(STOP + 25)), None);
    assert!(set_levels(&mut rig, alone).is_empty());
    assert_eq!(rig.amends()[0].1, set.stop_id.unwrap());
    assert_eq!(rig.amends().len(), 1);
}

#[test]
fn an_answer_about_an_earlier_account_moves_no_stop_of_this_one() {
    let (mut rig, set) = protected(2, Bracket::whole(Some(dec(STOP)), None));
    set_levels(&mut rig, Bracket::whole(Some(dec(STOP + 25)), None));
    let request = rig.amends()[0].0;
    rig.say(account(LOGIN + 1));
    let theirs = OrderReport {
        id: Some("a1b2-1".to_owned()),
        ..stop_at(&set, STOP - 50)
    };
    rig.next_snapshot_of(std::slice::from_ref(&theirs), 2);
    rig.result(request, None);
    rig.say(PluginToHostMsg::PositionReport(position(3)));
    rig.next_snapshot_of(std::slice::from_ref(&theirs), 3);
    rig.order(OrderReport {
        status: OrderStatus::Cancelled,
        ..theirs
    });
    let next = rig.sets().pop().unwrap();
    let sent = (next.quantity, next.stop_price);
    assert_eq!(sent, (dec(3), Some(dec(STOP - 50))));
}
