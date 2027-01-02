//! The protective set: one at a time, sent once, of the size that is open, and never
//! called confirmed before the broker holds it.

use quantick_broker_plugin::PluginCore;
use quantick_broker_plugin::machine::{
    MODE_REFUSED, NO_BRACKET, NO_LADDER, NO_LEVELS, NO_PAIR, NO_STOP, NO_TICK, PAIR_APART,
    PAIR_ENDS, SET_ENDING, SET_WAITS, STOP_AWAY, STOP_BEHIND, STOP_COMING, STOP_LEFT, STOP_OVER,
    STOP_SIZE, STOP_TRIGGERED, STOP_TURNED, STOP_WRONG,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    MarginMode, OrderKind, OrderPlace, OrderReport, OrderRole, OrderSide, OrderStatus,
    PluginToHostMsg, PositionReport, ProtectPlace, StopStyle, TradeMode,
};
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, ExitPart, ExitReason, OrderId, OrderIntent, RejectReason,
    VenueEvent,
};

use crate::rig::{
    CHART, LOGIN, OFFSET, OTHER_CHART, PRICE, Rig, SYMBOL, account, account_of, blocked, config,
    dec, foreign, ids_of, no_net, position, quote, report,
};

pub const STOP: i64 = PRICE - 100;
pub const TARGET: i64 = PRICE + 200;
pub const TICK: i64 = 5;
/// How long a venue may correct a pair of which one part filled.
const GRACE_MS: i64 = 2_000;

pub fn step() -> PluginToHostMsg {
    let mut message = quote(SYMBOL, PRICE);
    if let PluginToHostMsg::QuoteReference { tick_size, .. } = &mut message {
        *tick_size = Some(dec(TICK));
    }
    message
}

pub fn holding(net: i64) -> Rig {
    let mut rig = Rig::open(config(), net);
    rig.say(step());
    rig
}

pub fn both() -> Bracket {
    Bracket::whole(Some(dec(STOP)), Some(dec(TARGET)))
}

fn stop_only() -> Bracket {
    Bracket::whole(Some(dec(STOP)), None)
}

fn buy(quantity: i64, bracket: Bracket) -> OrderIntent {
    OrderIntent::market(Side::Buy, dec(quantity)).with_bracket(bracket)
}

/// The state of one order of `set`.
pub fn leg(set: &ProtectPlace, role: OrderRole, status: OrderStatus, filled: i64) -> OrderReport {
    let stop = role == OrderRole::Stop;
    let (id, kind, price) = if stop {
        (&set.stop_id, OrderKind::Stop, set.stop_limit)
    } else {
        (&set.target_id, OrderKind::Limit, set.target_price)
    };
    OrderReport {
        id: Some(id.clone().expect("the set has this order")),
        own: true,
        side: set.side,
        kind,
        role: Some(role),
        quantity: set.quantity,
        filled: dec(filled),
        avg_price: (filled != 0).then(|| dec(PRICE)),
        price,
        stop_price: if stop { set.stop_price } else { None },
        triggered: stop.then_some(false),
        ..foreign("5501", status)
    }
}

pub fn rows(set: &ProtectPlace, status: OrderStatus) -> Vec<OrderReport> {
    let stop = set.stop_id.as_ref().map(|_| OrderRole::Stop);
    let target = set.target_id.as_ref().map(|_| OrderRole::Target);
    let roles = stop.into_iter().chain(target);
    roles.map(|role| leg(set, role, status, 0)).collect()
}

fn answer_set(rig: &mut Rig, set: &ProtectPlace, status: OrderStatus) -> Vec<VenueEvent> {
    let rows = rows(set, status).into_iter();
    rows.flat_map(|row| rig.order(row)).collect()
}

fn last_set(rig: &Rig) -> ProtectPlace {
    rig.sets().pop().expect("a set left")
}

fn state(rig: &mut Rig, said: PositionReport) {
    rig.say(PluginToHostMsg::PositionReport(said));
}

/// Bought `quantity` with `bracket`, all filled and stated; the set just left.
pub fn entered(quantity: i64, bracket: Bracket) -> (Rig, ProtectPlace) {
    let mut rig = holding(0);
    let (_, sent) = rig.submit(buy(quantity, bracket));
    rig.order(report(&sent, OrderStatus::Filled, quantity));
    state(&mut rig, position(quantity));
    let set = last_set(&rig);
    (rig, set)
}

/// The same with the set at the broker.
pub fn protected(quantity: i64, bracket: Bracket) -> (Rig, ProtectPlace) {
    let (mut rig, set) = entered(quantity, bracket);
    answer_set(&mut rig, &set, OrderStatus::Working);
    assert_eq!(rig.core.stop_trouble(), None);
    (rig, set)
}

fn cancelled(rig: &Rig) -> Vec<String> {
    rig.cancels().into_iter().map(|(_, id)| id).collect()
}

/// The broker ends each order of `set` as its cancel arrives.
fn confirm_cancels(rig: &mut Rig, set: &ProtectPlace) {
    for row in rows(set, OrderStatus::Cancelled) {
        if cancelled(rig).contains(row.id.as_ref().unwrap()) {
            rig.order(row);
        }
    }
}

fn close(rig: &mut Rig, amount: CloseAmount) -> OrderPlace {
    let before = rig.placed().len();
    rig.press(|core| core.close(amount));
    assert_eq!(rig.placed().len(), before + 1);
    rig.placed().pop().unwrap()
}

pub fn set_levels(rig: &mut Rig, bracket: Bracket) -> Vec<VenueEvent> {
    rig.press(|core| core.amend_bracket(BracketTarget::Position, bracket))
}

pub fn held(rig: &Rig) -> (Option<i64>, Option<i64>) {
    let open = rig.core.book().position().expect("a position");
    let whole = |price: rust_decimal::Decimal| i64::try_from(price).unwrap();
    (open.stop_loss.map(whole), open.take_profit.map(whole))
}

fn says(events: &[VenueEvent], sentence: &'static str) -> bool {
    events.contains(&VenueEvent::Rejected(RejectReason::Blocked(sentence)))
}

// --- the first set --------------------------------------------------------

#[test]
fn an_entry_gets_its_stop_and_target_in_one_set_at_its_first_fill() {
    let mut rig = holding(0);
    let (_, sent) = rig.submit(buy(3, both()));
    assert!(rig.sets().is_empty(), "nothing is open yet");
    rig.order(report(&sent, OrderStatus::PartiallyFilled, 1));
    let set = last_set(&rig);
    assert_eq!((set.side, set.quantity), (OrderSide::Sell, dec(1)));
    assert_eq!(set.symbol, SYMBOL);
    assert_eq!(set.stop_price, Some(dec(STOP)));
    let limit = STOP - TICK * i64::from(OFFSET);
    assert_eq!(set.stop_limit, Some(dec(limit)));
    assert_eq!(set.target_price, Some(dec(TARGET)));
    assert_eq!(ids_of(&set).len(), 2);
}

#[test]
fn the_stop_of_a_short_buys_above_it() {
    let mut rig = holding(0);
    let above = Bracket::whole(Some(dec(PRICE + 100)), None);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)).with_bracket(above));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    let set = last_set(&rig);
    let limit = PRICE + 100 + TICK * i64::from(OFFSET);
    assert_eq!((set.side, set.quantity), (OrderSide::Buy, dec(2)));
    assert_eq!(set.stop_limit, Some(dec(limit)));
    assert_eq!((set.target_id, set.target_price), (None, None));
}

#[test]
fn a_plugin_whose_stops_are_market_orders_gets_no_limit_and_needs_no_step() {
    let mut rig = Rig::unconnected(config());
    rig.execution.stops = StopStyle::Market;
    rig.connect(LOGIN);
    rig.snapshot(0);
    let (_, sent) = rig.submit(buy(1, stop_only()));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    assert_eq!(last_set(&rig).stop_limit, None);
}

#[test]
fn a_stop_is_the_positions_only_once_the_broker_holds_it() {
    let (mut rig, set) = entered(2, both());
    assert_eq!(held(&rig), (None, None));
    assert_eq!(rig.core.entry_block(), Some(STOP_COMING));
    answer_set(&mut rig, &set, OrderStatus::Queued);
    assert_eq!(held(&rig), (None, None));
    let events = answer_set(&mut rig, &set, OrderStatus::Working);
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
    assert_eq!(rig.core.entry_block(), None);
    let confirmed = VenueEvent::BracketSet {
        stop_loss: Some(dec(STOP)),
        take_profit: Some(dec(TARGET)),
    };
    assert!(events.contains(&confirmed), "{events:?}");
}

#[test]
fn a_protective_order_is_no_working_entry_and_keeps_the_venue_from_being_idle() {
    let (rig, _) = protected(2, both());
    assert!(rig.core.working_orders().is_empty());
    assert_eq!(rig.core.in_flight(), 0);
    assert!(rig.core.holds_a_set());
}

#[test]
fn what_cannot_be_carried_is_refused_before_anything_leaves() {
    let half = |stop: i64| ExitPart {
        quantity: Some(dec(1)),
        stop_loss: Some(dec(stop)),
        take_profit: None,
    };
    let ladder = Bracket::ladder(&[half(STOP), half(STOP - 50)]).unwrap();
    let resting = OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 50)).with_bracket(stop_only());
    let mut rig = holding(0);
    for (intent, sentence) in [(buy(2, ladder), NO_LADDER), (resting, NO_BRACKET)] {
        assert_eq!(blocked(&rig.core.submit(intent)), Some(sentence));
    }
    let above = Bracket::whole(Some(dec(PRICE + 100)), None);
    assert_eq!(
        rig.core.submit(buy(1, above)),
        [VenueEvent::Rejected(RejectReason::StopLossOnWrongSide(
            Side::Buy
        ))]
    );
    let below = Bracket::whole(None, Some(dec(PRICE - 100)));
    assert_eq!(
        rig.core.submit(buy(1, below)),
        [VenueEvent::Rejected(RejectReason::TakeProfitOnWrongSide(
            Side::Buy
        ))]
    );
    rig.after(0);
    assert!(rig.placed().is_empty());
}

#[test]
fn a_limit_stop_needs_the_step_of_the_contract_and_the_offset() {
    let mut rig = Rig::ready();
    assert_eq!(
        blocked(&rig.core.submit(buy(1, stop_only()))),
        Some(NO_TICK)
    );
    rig.say(step());
    let core = std::mem::replace(&mut rig.core, PluginCore::new(config(), CHART));
    rig.core = core.with_stop_offset(0);
    assert_eq!(
        blocked(&rig.core.submit(buy(1, stop_only()))),
        Some(NO_TICK)
    );
}

#[test]
fn a_pair_the_plugin_cannot_link_is_refused_and_a_stop_alone_goes() {
    let mut rig = Rig::unconnected(config());
    rig.execution.linked_exits = false;
    rig.connect(LOGIN);
    rig.snapshot(0);
    rig.say(step());
    assert_eq!(blocked(&rig.core.submit(buy(1, both()))), Some(NO_PAIR));
    rig.submit(buy(1, stop_only()));
}

// --- another size ---------------------------------------------------------

#[test]
fn an_entry_that_fills_on_keeps_the_first_stop_until_it_is_final() {
    let mut rig = holding(0);
    let (_, sent) = rig.submit(buy(3, both()));
    rig.order(report(&sent, OrderStatus::PartiallyFilled, 1));
    let first = last_set(&rig);
    answer_set(&mut rig, &first, OrderStatus::Working);
    rig.order(report(&sent, OrderStatus::PartiallyFilled, 2));
    rig.wait_out();
    assert!(cancelled(&rig).is_empty(), "the entry still fills");
    assert_eq!(rig.core.entry_block(), Some(STOP_SIZE));

    rig.order(report(&sent, OrderStatus::Filled, 3));
    state(&mut rig, position(3));
    let [stop, target] = &ids_of(&first)[..] else {
        panic!("a pair");
    };
    assert_eq!(
        cancelled(&rig),
        std::slice::from_ref(target),
        "the stop goes last"
    );
    confirm_cancels(&mut rig, &first);
    assert_eq!(cancelled(&rig), [target.clone(), stop.clone()]);
    assert_eq!(rig.sets().len(), 1, "one set at a time");
    confirm_cancels(&mut rig, &first);
    let second = last_set(&rig);
    assert_eq!((rig.sets().len(), second.quantity), (2, dec(3)));
    assert_eq!(second.stop_price, first.stop_price);
    assert_eq!(second.target_price, first.target_price);
}

#[test]
fn a_stop_the_venue_cancels_with_its_target_is_replaced_all_the_same() {
    let (mut rig, first) = protected(2, both());
    let (_, sent) = rig.submit(buy(1, Bracket::none()));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    state(&mut rig, position(3));
    // The venue takes both away for one cancel.
    answer_set(&mut rig, &first, OrderStatus::Cancelled);
    assert_eq!(cancelled(&rig).len(), 1);
    assert_eq!(last_set(&rig).quantity, dec(3));
}

#[test]
fn an_added_entry_brings_its_levels_and_takes_none_away() {
    let (mut rig, first) = protected(2, both());
    let closer = Bracket::whole(Some(dec(STOP + 50)), None);
    let (_, sent) = rig.submit(buy(1, closer));
    assert!(cancelled(&rig).is_empty());
    rig.order(report(&sent, OrderStatus::Filled, 1));
    state(&mut rig, position(3));
    confirm_cancels(&mut rig, &first);
    confirm_cancels(&mut rig, &first);
    let set = last_set(&rig);
    assert_eq!(set.quantity, dec(3));
    assert_eq!(set.stop_price, Some(dec(STOP + 50)));
    assert_eq!(set.target_price, Some(dec(TARGET)));
}

#[test]
fn a_partial_close_goes_first_and_the_stop_is_renewed_after_it() {
    let (mut rig, first) = protected(3, stop_only());
    let sent = close(&mut rig, CloseAmount::Partial(dec(1)));
    assert!(cancelled(&rig).is_empty());
    rig.order(report(&sent, OrderStatus::Filled, 1));
    state(&mut rig, position(2));
    assert!(cancelled(&rig).is_empty(), "the position was not read yet");
    rig.next_snapshot_of(&rows(&first, OrderStatus::Working), 2);
    assert_eq!(cancelled(&rig), ids_of(&first));
    assert_eq!(rig.sets().len(), 1);
    confirm_cancels(&mut rig, &first);
    assert_eq!((rig.sets().len(), last_set(&rig).quantity), (2, dec(2)));
}

#[test]
fn a_whole_close_leaves_at_once_and_the_set_goes_when_nothing_is_open() {
    let (mut rig, set) = protected(2, stop_only());
    let sent = close(&mut rig, CloseAmount::All);
    assert!(cancelled(&rig).is_empty());
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(cancelled(&rig), ids_of(&set));
    assert_eq!(rig.core.entry_block(), Some(STOP_LEFT));
    confirm_cancels(&mut rig, &set);
    state(&mut rig, position(0));
    assert_eq!(rig.core.entry_block(), None);
    rig.next_snapshot(0);
    rig.wait_out();
    assert_eq!((rig.sets().len(), rig.cancels().len()), (1, 1));
}

#[test]
fn the_venue_has_two_seconds_to_shrink_the_stop_of_a_target_that_filled_in_part() {
    for shrinks in [true, false] {
        let (mut rig, set) = protected(2, both());
        rig.order(leg(
            &set,
            OrderRole::Target,
            OrderStatus::PartiallyFilled,
            1,
        ));
        state(&mut rig, position(1));
        rig.after(GRACE_MS - 1);
        assert!(cancelled(&rig).is_empty());
        if shrinks {
            let smaller = OrderReport {
                quantity: dec(1),
                ..leg(&set, OrderRole::Stop, OrderStatus::Working, 0)
            };
            rig.order(smaller);
            rig.after(GRACE_MS);
            assert!(cancelled(&rig).is_empty());
            assert_eq!(rig.core.stop_trouble(), None);
        } else {
            rig.after(1);
            assert_eq!(cancelled(&rig), [set.target_id.unwrap()]);
        }
    }
}

#[test]
fn the_other_order_of_a_filled_one_is_left_to_the_venue_for_two_seconds() {
    let (mut rig, set) = protected(2, both());
    let events = rig.order(leg(&set, OrderRole::Target, OrderStatus::Filled, 2));
    let closed = events.iter().find_map(|event| match event {
        VenueEvent::Closed { trade, .. } => Some(trade.exit_reason),
        _ => None,
    });
    assert_eq!(closed, Some(ExitReason::TakeProfit));
    state(&mut rig, position(0));
    rig.after(GRACE_MS - 1);
    assert!(cancelled(&rig).is_empty());
    rig.after(1);
    assert_eq!(cancelled(&rig), [set.stop_id.unwrap()]);
}

#[test]
fn a_stop_that_fills_is_booked_as_a_stop() {
    let (mut rig, set) = protected(2, stop_only());
    let events = rig.order(leg(&set, OrderRole::Stop, OrderStatus::Filled, 2));
    let stopped = |event: &VenueEvent| matches!(event, VenueEvent::Closed { trade, .. } if trade.exit_reason == ExitReason::StopLoss);
    assert!(events.iter().any(stopped), "{events:?}");
    state(&mut rig, position(0));
    rig.wait_out();
    assert_eq!((rig.sets().len(), rig.cancels().len()), (1, 0));
    assert!(!rig.core.holds_a_set());
}

// --- not confirmed --------------------------------------------------------

#[test]
fn an_unanswered_set_is_in_doubt_and_no_other_leaves_beside_it() {
    let (mut rig, set) = entered(2, both());
    rig.wait_out();
    assert_eq!(rig.in_doubt(), ids_of(&set));
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    assert_eq!(rig.core.stop_trouble(), Some(NO_STOP));
    let again = rig.press(PluginCore::protect_again);
    assert_eq!(blocked(&again), Some(ORDER_IN_DOUBT));
    rig.wait_out();
    assert_eq!(rig.sets().len(), 1);
}

#[test]
fn after_an_acknowledgement_one_press_sets_the_same_levels_again() {
    let (mut rig, first) = entered(2, both());
    rig.wait_out();
    rig.next_snapshot(2);
    rig.acknowledge();
    rig.wait_out();
    assert_eq!(rig.sets().len(), 1, "nothing goes by itself");
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    rig.press(PluginCore::protect_again);
    let second = last_set(&rig);
    assert_eq!(rig.sets().len(), 2);
    assert_eq!(second.stop_price, first.stop_price);
    assert_eq!(second.target_price, first.target_price);
    assert_eq!(second.quantity, dec(2));
}

#[test]
fn a_refused_set_is_said_and_sent_again_only_by_a_press() {
    let (mut rig, set) = entered(2, stop_only());
    let events = answer_set(&mut rig, &set, OrderStatus::Rejected);
    let refused = |event: &VenueEvent| {
        matches!(
            event,
            VenueEvent::Rejected(RejectReason::Venue {
                request: Some(quantick_trading::VenueRequest::Stops),
                ..
            })
        )
    };
    assert!(events.iter().any(refused), "{events:?}");
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    let mut said = Vec::new();
    for _ in 0..3 {
        said.extend(rig.wait_out());
    }
    let times = said
        .iter()
        .filter(|event| says(&[(*event).clone()], NO_STOP));
    assert_eq!(times.count(), 1, "said once");
    assert_eq!(rig.sets().len(), 1);
    rig.press(PluginCore::protect_again);
    rig.press(PluginCore::protect_again);
    assert_eq!(rig.sets().len(), 2, "the second press finds one on its way");
}

#[test]
fn a_stop_the_broker_takes_away_is_said_and_not_sent_again() {
    let (mut rig, set) = protected(2, stop_only());
    answer_set(&mut rig, &set, OrderStatus::Cancelled);
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    assert_eq!(held(&rig), (None, None));
    assert!(says(&rig.wait_out(), NO_STOP));
    assert_eq!(rig.sets().len(), 1);
}

#[test]
fn a_stop_refused_beside_a_working_target_is_set_again_alone_by_one_press() {
    let (mut rig, set) = entered(2, both());
    rig.order(leg(&set, OrderRole::Target, OrderStatus::Working, 0));
    rig.order(leg(&set, OrderRole::Stop, OrderStatus::Rejected, 0));
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    rig.press(PluginCore::protect_again);
    let again = last_set(&rig);
    assert_eq!((rig.sets().len(), cancelled(&rig).len()), (2, 0));
    assert_eq!((again.stop_price, again.target_id), (Some(dec(STOP)), None));
}

#[test]
fn a_set_is_not_sent_again_after_the_link_returns() {
    let (mut rig, set) = entered(2, stop_only());
    rig.reconnect(1_000, LOGIN);
    assert_eq!(rig.in_doubt(), ids_of(&set));
    rig.say(step());
    rig.answer(&rows(&set, OrderStatus::Working), position(2), true);
    rig.after(0);
    assert_eq!(held(&rig), (Some(STOP), None));
    assert_eq!(rig.core.stop_trouble(), None);
    assert_eq!(rig.sets().len(), 1);
}

#[test]
fn a_stop_a_snapshot_leaves_out_is_unknown_and_not_gone() {
    let (mut rig, set) = protected(2, stop_only());
    rig.press(|core| {
        core.ask();
        Vec::new()
    });
    rig.snapshot(2);
    assert_eq!(rig.in_doubt(), ids_of(&set));
    assert_eq!(held(&rig), (None, None));
    rig.wait_out();
    assert_eq!(rig.sets().len(), 1);
}

#[test]
fn a_refused_cancel_is_said_and_neither_it_nor_a_set_goes_again() {
    let (mut rig, set) = protected(3, stop_only());
    let sent = close(&mut rig, CloseAmount::Partial(dec(1)));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    rig.next_snapshot_of(&rows(&set, OrderStatus::Working), 2);
    let (request, _) = rig.cancels()[0].clone();
    let events = rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: false,
        reason: None,
        text: Some("not now".to_owned()),
    });
    assert!(names_what_may_open(&events, &set), "{events:?}");
    rig.wait_out();
    assert_eq!((rig.cancels().len(), rig.sets().len()), (1, 1));
    assert_eq!(rig.core.entry_block(), Some(STOP_OVER));
}

/// Whether the trader read which order is left, that it can open a position, and that
/// in whole.
fn names_what_may_open(events: &[VenueEvent], set: &ProtectPlace) -> bool {
    let id = set.stop_id.as_ref().unwrap();
    events.iter().any(|event| match event {
        VenueEvent::Rejected(RejectReason::Venue { message, .. }) => {
            let said = message.as_str();
            said.contains(id.as_str())
                && said.contains("OPEN A POSITION")
                && !message.is_truncated()
        }
        _ => false,
    })
}

#[test]
fn a_stop_that_cannot_be_cancelled_with_nothing_open_is_named_and_holds_entries() {
    let (mut rig, set) = protected(2, stop_only());
    let sent = close(&mut rig, CloseAmount::All);
    rig.order(report(&sent, OrderStatus::Filled, 2));
    state(&mut rig, position(0));
    let (request, id) = rig.cancels()[0].clone();
    let events = rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: false,
        reason: None,
        text: Some("not now".to_owned()),
    });
    assert!(names_what_may_open(&events, &set), "{events:?}");
    rig.wait_out();
    assert_eq!(rig.cancels().len(), 1);
    assert_eq!(rig.core.entry_block(), Some(STOP_LEFT));
    assert!(STOP_LEFT.contains("CAN OPEN ONE"));
    let line = rig.core.stop_trouble_in_full().unwrap();
    assert!(line.contains(&id), "{line}");
}

#[test]
fn a_triggered_stop_that_rests_is_said_and_a_close_takes_it_along() {
    let (mut rig, set) = protected(2, stop_only());
    let triggered = OrderReport {
        triggered: Some(true),
        ..leg(&set, OrderRole::Stop, OrderStatus::Working, 0)
    };
    rig.order(triggered);
    assert_eq!(rig.core.entry_block(), Some(STOP_TRIGGERED));
    assert_eq!(held(&rig), (None, None));
    assert!(says(&rig.after(GRACE_MS), STOP_TRIGGERED));
    assert!(cancelled(&rig).is_empty());
    close(&mut rig, CloseAmount::All);
    assert_eq!(cancelled(&rig), ids_of(&set));
}

// --- another position -----------------------------------------------------

#[test]
fn a_position_that_turned_loses_the_old_set_at_once_and_inherits_no_level() {
    let (mut rig, set) = protected(2, stop_only());
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(3)));
    rig.order(report(&sent, OrderStatus::Filled, 3));
    state(&mut rig, position(-1));
    assert_eq!(cancelled(&rig), ids_of(&set));
    confirm_cancels(&mut rig, &set);
    rig.next_snapshot(-1);
    rig.wait_out();
    assert_eq!(rig.sets().len(), 1);
    assert_eq!(rig.core.stop_trouble(), None, "no stop was wanted");
}

#[test]
fn an_old_stop_left_on_the_wrong_side_is_said_for_as_long_as_it_rests() {
    let above = Bracket::whole(Some(dec(PRICE + 100)), None);
    for bracket in [Bracket::whole(None, None), above] {
        let (mut rig, set) = protected(1, stop_only());
        let reverse = OrderIntent::market(Side::Sell, dec(2)).with_bracket(bracket);
        let (_, sent) = rig.submit(reverse);
        rig.order(report(&sent, OrderStatus::Filled, 2));
        state(&mut rig, position(-1));
        let (request, _) = rig.cancels()[0].clone();
        rig.say(PluginToHostMsg::RequestResult {
            request,
            ok: false,
            reason: None,
            text: Some("not now".to_owned()),
        });
        assert_eq!(rig.core.stop_trouble(), Some(STOP_WRONG));
        assert_eq!(rig.core.entry_block(), Some(STOP_WRONG));
        assert!(says(&rig.after(GRACE_MS), STOP_WRONG));

        // It sells into the short, which the broker then holds twice.
        rig.order(leg(&set, OrderRole::Stop, OrderStatus::Filled, 1));
        state(&mut rig, position(-2));
        assert_eq!(rig.net(), dec(-2));
    }
}

#[test]
fn a_reverse_that_passes_through_flat_still_gets_its_stop() {
    let above = Bracket::whole(Some(dec(PRICE + 100)), None);
    for old in [false, true] {
        let (mut rig, set) = if old {
            let (rig, set) = protected(2, stop_only());
            (rig, Some(set))
        } else {
            (holding(2), None)
        };
        let reverse = OrderIntent::market(Side::Sell, dec(3)).with_bracket(above);
        let (_, sent) = rig.submit(reverse);
        for (status, filled, net) in [
            (OrderStatus::PartiallyFilled, 2, 0),
            (OrderStatus::Filled, 3, -1),
        ] {
            rig.order(report(&sent, status, filled));
            state(&mut rig, position(net));
            if let Some(set) = &set {
                confirm_cancels(&mut rig, set);
            }
        }
        let second = last_set(&rig);
        assert_eq!(
            (second.side, second.quantity),
            (OrderSide::Buy, dec(1)),
            "old set: {old}"
        );
        assert_eq!(second.stop_price, Some(dec(PRICE + 100)), "old set: {old}");
    }
}

#[test]
fn a_set_larger_than_the_position_goes_though_an_entry_still_fills() {
    let (mut rig, set) = protected(2, stop_only());
    let limit = OrderIntent::limit(Side::Buy, dec(5), dec(PRICE));
    let (_, resting) = rig.submit(limit);
    rig.order(report(&resting, OrderStatus::PartiallyFilled, 1));
    state(&mut rig, position(3));
    let sent = close(&mut rig, CloseAmount::Partial(dec(2)));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert!(cancelled(&rig).is_empty(), "the close is not read yet");
    let mut listed = rows(&set, OrderStatus::Working);
    listed.push(report(&resting, OrderStatus::PartiallyFilled, 1));
    rig.next_snapshot_of(&listed, 1);
    assert_eq!(cancelled(&rig), ids_of(&set));
}

#[test]
fn an_oversized_stop_is_asked_to_go_though_its_target_would_not() {
    for refused in [true, false] {
        let (mut rig, set) = protected(2, both());
        let sent = close(&mut rig, CloseAmount::Partial(dec(1)));
        rig.order(report(&sent, OrderStatus::Filled, 1));
        rig.next_snapshot_of(&rows(&set, OrderStatus::Working), 1);
        rig.after(GRACE_MS);
        let [stop, target] = &ids_of(&set)[..] else {
            panic!("a pair");
        };
        assert_eq!(cancelled(&rig), std::slice::from_ref(target));
        if refused {
            let (request, _) = rig.cancels()[0].clone();
            rig.say(PluginToHostMsg::RequestResult {
                request,
                ok: false,
                reason: None,
                text: None,
            });
        } else {
            rig.wait_out();
        }
        assert_eq!(
            cancelled(&rig),
            [target.clone(), stop.clone()],
            "refused: {refused}"
        );
        rig.order(leg(&set, OrderRole::Stop, OrderStatus::Cancelled, 0));
        assert_eq!(rig.core.stop_trouble(), Some(NO_STOP), "refused: {refused}");
    }
}

#[test]
fn a_reverse_with_its_own_stop_gets_that_one() {
    let (mut rig, set) = protected(2, stop_only());
    let above = Bracket::whole(Some(dec(PRICE + 100)), None);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(3)).with_bracket(above));
    rig.order(report(&sent, OrderStatus::PartiallyFilled, 1));
    assert!(cancelled(&rig).is_empty(), "still long");
    rig.order(report(&sent, OrderStatus::Filled, 3));
    state(&mut rig, position(-1));
    assert_eq!(cancelled(&rig), ids_of(&set));
    assert_eq!(rig.sets().len(), 1);
    confirm_cancels(&mut rig, &set);
    let second = last_set(&rig);
    assert_eq!((second.side, second.quantity), (OrderSide::Buy, dec(1)));
    assert_eq!(second.stop_price, Some(dec(PRICE + 100)));
}

#[test]
fn nothing_is_sent_or_cancelled_while_the_position_is_unknown() {
    let (mut rig, _) = protected(2, stop_only());
    state(&mut rig, no_net());
    rig.wait_out();
    assert_eq!((rig.sets().len(), rig.cancels().len()), (1, 0));

    let (mut rig, set) = entered(2, stop_only());
    answer_set(&mut rig, &set, OrderStatus::Rejected);
    state(&mut rig, no_net());
    let events = rig.press(PluginCore::protect_again);
    assert!(blocked(&events).is_some());
    assert_eq!(rig.sets().len(), 1);
}

#[test]
fn an_inferred_zero_keeps_the_stop_and_holds_entries() {
    let (mut rig, set) = protected(2, stop_only());
    let sent = close(&mut rig, CloseAmount::All);
    rig.say(PluginToHostMsg::PositionReport(PositionReport {
        inferred: true,
        ..position(2)
    }));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    let inferred = PositionReport {
        inferred: true,
        ..position(0)
    };
    rig.after(1_000);
    rig.answer(&rows(&set, OrderStatus::Working), inferred, true);
    rig.after(0);
    assert!(cancelled(&rig).is_empty());
    assert_eq!(rig.core.entry_block(), Some(STOP_LEFT));
}

#[test]
fn a_position_gone_while_the_link_was_down_leaves_the_stop_to_a_flatten() {
    let (mut rig, set) = protected(2, stop_only());
    rig.reconnect(1_000, LOGIN);
    let working = rows(&set, OrderStatus::Working);
    rig.answer(&working, position(0), true);
    rig.next_snapshot_of(&working, 0);
    assert!(rig.core.book().position().is_none());
    assert!(cancelled(&rig).is_empty(), "nothing proves that it closed");
    assert_eq!(rig.core.entry_block(), Some(STOP_LEFT));
}

#[test]
fn another_account_gets_no_set_and_the_levels_are_forgotten() {
    let (mut rig, set) = entered(2, stop_only());
    answer_set(&mut rig, &set, OrderStatus::Rejected);
    rig.say(account(LOGIN + 1));
    rig.say(step());
    rig.next_snapshot(2);
    rig.wait_out();
    assert_eq!((rig.sets().len(), rig.cancels().len()), (1, 0));
    assert_eq!(rig.core.stop_trouble(), None);
    let events = rig.press(PluginCore::protect_again);
    assert!(blocked(&events).is_some());
}

#[test]
fn a_flatten_cancels_the_set_itself_and_what_it_leaves_open_gets_no_new_one() {
    let (mut rig, set) = protected(2, stop_only());
    rig.press(|core| core.flatten());
    assert!(cancelled(&rig).is_empty());
    let request = rig.flattens()[0].0;
    answer_set(&mut rig, &set, OrderStatus::Cancelled);
    let events = rig.press(PluginCore::protect_again);
    assert_eq!(blocked(&events), Some(SET_WAITS));
    rig.flatten_answer(request, false, &[], None, Some("not closed"));
    rig.next_snapshot(2);
    let said = rig.wait_out();
    assert_eq!(rig.sets().len(), 1);
    assert_eq!(rig.core.stop_trouble(), Some(NO_STOP));
    let earlier = says(&said, NO_STOP);
    rig.press(PluginCore::protect_again);
    assert_eq!(rig.sets().len(), 2, "said {earlier}, and one press sets it");
}

#[test]
fn a_flatten_ends_a_renewal_that_was_under_way() {
    let (mut rig, set) = protected(2, stop_only());
    let (_, sent) = rig.submit(buy(1, Bracket::none()));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    state(&mut rig, position(3));
    assert_eq!(cancelled(&rig), ids_of(&set));
    rig.press(|core| core.flatten());
    confirm_cancels(&mut rig, &set);
    let request = rig.flattens()[0].0;
    rig.flatten_answer(request, false, &[], None, None);
    rig.next_snapshot(3);
    rig.wait_out();
    assert_eq!(rig.sets().len(), 1);
}

// --- taken over -----------------------------------------------------------

/// A set of an earlier run.
fn earlier(quantity: i64) -> ProtectPlace {
    let (_, set) = entered(quantity, both());
    ProtectPlace {
        stop_id: Some("a1b2-7".to_owned()),
        target_id: Some("a1b2-8".to_owned()),
        ..set
    }
}

fn restarted(set: &ProtectPlace, net: i64) -> Rig {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    rig.say(step());
    rig.answer(&rows(set, OrderStatus::Working), position(net), true);
    rig.after(0);
    rig
}

#[test]
fn a_set_of_an_earlier_run_is_taken_over_with_its_levels() {
    let set = earlier(2);
    let mut rig = restarted(&set, 2);
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
    assert_eq!(rig.core.entry_block(), None);
    answer_set(&mut rig, &set, OrderStatus::Cancelled);
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    rig.press(PluginCore::protect_again);
    assert_eq!(last_set(&rig).stop_price, Some(dec(STOP)));
}

/// The set at the broker when the next run starts: that of `first`, and what a hand
/// then added to make it a stop and a target.
fn left_behind(first: Bracket) -> ProtectPlace {
    let (mut rig, set) = protected(2, first);
    if first == both() {
        return set;
    }
    set_levels(&mut rig, both());
    let added = last_set(&rig);
    ProtectPlace {
        stop_id: set.stop_id.clone().or(added.stop_id),
        stop_price: set.stop_price.or(added.stop_price),
        stop_limit: set.stop_limit.or(added.stop_limit),
        target_id: set.target_id.clone().or(added.target_id),
        target_price: set.target_price.or(added.target_price),
        ..set
    }
}

#[test]
fn after_a_restart_a_pair_that_is_not_linked_is_still_said_so_and_still_moves() {
    let renamed = ProtectPlace {
        target_id: Some("renamed-9".to_owned()),
        ..earlier(2)
    };
    let both_renamed = ProtectPlace {
        stop_id: Some("renamed-7".to_owned()),
        target_id: Some("renamed-8".to_owned()),
        ..earlier(2)
    };
    let cases = [
        ("sent as one", left_behind(both()), false),
        ("of an earlier run, sent as one", earlier(2), false),
        ("a target added", left_behind(stop_only()), true),
        ("a stop added", left_behind(target_only()), true),
        ("an id that tells nothing", renamed, true),
        ("two such ids in a row", both_renamed, true),
    ];
    for (case, set, apart) in cases {
        let mut rig = Rig::unconnected(config());
        rig.connect(LOGIN);
        rig.say(step());
        let mut events = rig.answer(&rows(&set, OrderStatus::Working), position(2), true);
        events.extend(rig.after(0));
        assert_eq!(held(&rig), (Some(STOP), Some(TARGET)), "{case}");
        assert_eq!(rig.core.pair_is_apart(), apart, "{case}");
        assert_eq!(says(&events, PAIR_APART), apart, "{case}");
        let moved = Bracket::whole(Some(dec(STOP - TICK)), Some(dec(TARGET)));
        assert!(set_levels(&mut rig, moved).is_empty(), "{case}");
        assert_eq!(rig.amends().len(), 1, "{case}");
    }
}

#[test]
fn a_position_found_without_a_set_is_said_to_have_none() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    rig.snapshot(2);
    assert_eq!(held(&rig), (None, None));
    assert_eq!(rig.core.stop_trouble(), None);
    assert!(!rig.core.holds_a_set());
    let events = rig.press(PluginCore::protect_again);
    assert_eq!(blocked(&events), Some(NO_LEVELS));
    assert!(!NO_LEVELS.contains("may"));
}

#[test]
fn a_set_of_an_earlier_run_that_covers_too_little_is_renewed() {
    let set = earlier(1);
    let mut rig = restarted(&set, 3);
    confirm_cancels(&mut rig, &set);
    confirm_cancels(&mut rig, &set);
    assert_eq!((rig.sets().len(), last_set(&rig).quantity), (1, dec(3)));
}

// --- by hand --------------------------------------------------------------

#[test]
fn an_open_position_without_a_set_takes_a_stop_by_hand() {
    let mut rig = holding(2);
    assert_eq!(rig.core.stop_trouble(), None);
    assert!(set_levels(&mut rig, stop_only()).is_empty());
    assert_eq!(last_set(&rig).quantity, dec(2));
    assert_eq!(rig.core.entry_block(), Some(STOP_COMING));
}

fn target_only() -> Bracket {
    Bracket::whole(None, Some(dec(TARGET)))
}

#[test]
fn the_missing_order_leaves_alone_and_the_one_left_ends_with_the_position() {
    for (first, new, old) in [
        (target_only(), OrderRole::Stop, OrderRole::Target),
        (stop_only(), OrderRole::Target, OrderRole::Stop),
    ] {
        let (mut rig, set) = protected(2, first);
        assert!(set_levels(&mut rig, both()).is_empty());
        let added = last_set(&rig);
        let sent = Bracket::whole(added.stop_price, added.target_price);
        let alone = [stop_only(), target_only()][usize::from(new == OrderRole::Target)];
        assert_eq!((rig.sets().len(), sent), (2, alone));
        let events = rig.order(leg(&added, new, OrderStatus::Working, 0));
        assert!(says(&events, PAIR_APART) && rig.core.pair_is_apart());
        assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));
        assert_eq!(rig.core.stop_trouble(), None);
        assert!(cancelled(&rig).is_empty());

        // The broker does not link them: the one that is left goes at once.
        let events = rig.order(leg(&added, new, OrderStatus::Filled, 2));
        assert_eq!(
            cancelled(&rig),
            [leg(&set, old, OrderStatus::Working, 0).id.unwrap()]
        );
        assert!(says(&events, PAIR_ENDS), "{events:?}");

        // It filled before its cancel came: what that opened is bare, and stays said.
        let events = rig.order(leg(&set, old, OrderStatus::Filled, 2));
        assert!(says(&events, STOP_TURNED), "{events:?}");
        assert_eq!(rig.core.stop_trouble(), Some(STOP_TURNED));
    }
}

#[test]
fn a_refused_target_leaves_the_stop_beside_it_as_it_was() {
    let (mut rig, _) = protected(2, stop_only());
    for sets in [2, 3] {
        set_levels(&mut rig, both());
        assert_eq!((rig.sets().len(), cancelled(&rig).len()), (sets, 0));
        let refused = leg(&last_set(&rig), OrderRole::Target, OrderStatus::Rejected, 0);
        rig.order(refused);
        assert!(rig.core.stops_rest_at_broker());
    }
}

#[test]
fn one_order_of_a_set_is_taken_away_by_hand_and_the_other_stays() {
    for (left, gone, stays) in [
        (stop_only(), OrderRole::Target, OrderRole::Stop),
        (target_only(), OrderRole::Stop, OrderRole::Target),
    ] {
        for venue_ends_both in [false, true] {
            let (mut rig, set) = protected(2, both());
            assert!(set_levels(&mut rig, left).is_empty());
            let row = leg(&set, gone, OrderStatus::Cancelled, 0);
            assert_eq!(cancelled(&rig), [row.id.clone().unwrap()]);
            rig.order(row);
            assert_eq!(rig.core.stop_trouble(), None);
            if venue_ends_both {
                rig.order(leg(&set, stays, OrderStatus::Cancelled, 0));
                let again = last_set(&rig);
                let sent = Bracket::whole(again.stop_price, again.target_price);
                assert_eq!(sent, left);
            }
            rig.wait_out();
            assert_eq!(rig.sets().len(), 1 + usize::from(venue_ends_both));
            assert_eq!(cancelled(&rig).len(), 1);
        }
    }
}

#[test]
fn a_stop_whose_removal_is_refused_is_wanted_as_before() {
    let (mut rig, _) = protected(2, both());
    set_levels(&mut rig, target_only());
    let (request, _) = rig.cancels()[0].clone();
    rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: false,
        reason: None,
        text: None,
    });
    assert!(rig.core.stops_rest_at_broker());
    state(&mut rig, position(2));
    assert_eq!(held(&rig), (Some(STOP), Some(TARGET)));

    rig.core.hold_halt(&[]);
    let halted = [VenueEvent::Rejected(RejectReason::KillHalted)];
    assert_eq!(set_levels(&mut rig, target_only()), halted);
}

/// The target would not go for a smaller set, and ends later: the new stop fits.
#[test]
fn a_stop_that_fits_is_not_cancelled_to_bring_the_target_back() {
    let (mut rig, set) = protected(2, both());
    let sent = close(&mut rig, CloseAmount::Partial(dec(1)));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    rig.next_snapshot_of(&rows(&set, OrderStatus::Working), 1);
    rig.after(GRACE_MS);
    let (request, _) = rig.cancels()[0].clone();
    rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: false,
        reason: None,
        text: None,
    });
    rig.order(leg(&set, OrderRole::Stop, OrderStatus::Cancelled, 0));
    rig.press(PluginCore::protect_again);
    let stop = last_set(&rig);
    rig.order(leg(&stop, OrderRole::Stop, OrderStatus::Working, 0));
    rig.order(leg(&set, OrderRole::Target, OrderStatus::Cancelled, 0));
    assert!(!cancelled(&rig).contains(&stop.stop_id.unwrap()));
    let target = last_set(&rig);
    let sent = (target.stop_price, target.target_price, target.quantity);
    assert_eq!(sent, (None, Some(dec(TARGET)), dec(1)));
}

#[test]
fn an_order_of_the_old_position_gives_no_level_to_the_turned_one() {
    let (mut rig, set) = protected(2, both());
    let stop = Bracket::whole(Some(dec(PRICE + 100)), None);
    let turn = OrderIntent::market(Side::Sell, dec(4)).with_bracket(stop);
    let (_, sent) = rig.submit(turn);
    rig.order(report(&sent, OrderStatus::Filled, 4));
    state(&mut rig, position(-2));
    rig.after(GRACE_MS);
    for (request, _) in rig.cancels() {
        rig.say(PluginToHostMsg::RequestResult {
            request,
            ok: false,
            reason: None,
            text: None,
        });
    }
    answer_set(&mut rig, &set, OrderStatus::Cancelled);
    let new = last_set(&rig);
    assert_eq!((rig.sets().len(), new.target_id), (2, None));
    assert_eq!(new.stop_price, Some(dec(PRICE + 100)));
}

#[test]
fn an_order_not_filled_yet_takes_no_levels_by_hand() {
    let (mut rig, _) = protected(2, both());
    let order = BracketTarget::Order(OrderId(1));
    let events = rig.press(|core| core.amend_bracket(order, both()));
    assert_eq!(blocked(&events), Some(NO_BRACKET));
    assert_eq!((rig.sets().len(), rig.cancels().len()), (1, 0));
}

#[test]
fn a_trader_who_wants_no_stop_any_more_may_say_so_once_none_is_there() {
    let (mut rig, set) = entered(2, stop_only());
    answer_set(&mut rig, &set, OrderStatus::Rejected);
    assert_eq!(rig.core.entry_block(), Some(NO_STOP));
    assert!(set_levels(&mut rig, Bracket::none()).is_empty());
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_stop_by_hand_needs_a_position_and_a_demo_account() {
    let mut rig = holding(0);
    assert_eq!(
        set_levels(&mut rig, stop_only()),
        [VenueEvent::Rejected(RejectReason::NoPosition)]
    );
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let real = account_of(LOGIN, "example-demo", TradeMode::Real, MarginMode::Netting);
    rig.say(real);
    rig.next_snapshot(2);
    rig.say(step());
    assert_eq!(
        blocked(&set_levels(&mut rig, stop_only())),
        Some(MODE_REFUSED)
    );
    assert!(rig.sets().is_empty());

    let mut allowed = config();
    allowed.allow_real_account = true;
    let mut rig = Rig::unconnected(allowed);
    rig.connect(LOGIN);
    let real = account_of(LOGIN, "example-demo", TradeMode::Real, MarginMode::Netting);
    rig.say(real);
    rig.next_snapshot(2);
    rig.say(step());
    assert_eq!(blocked(&set_levels(&mut rig, stop_only())), None);
    assert_eq!(rig.sets().len(), 1);
}

// --- another chart --------------------------------------------------------

#[test]
fn a_chart_that_leaves_an_entry_without_its_stop_says_so_and_sets_it_on_return() {
    let mut rig = holding(0);
    let (_, sent) = rig.submit(buy(2, stop_only()));
    let events = rig.press(|core| core.set_symbol(OTHER_CHART));
    assert!(says(&events, STOP_AWAY), "{events:?}");
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert!(rig.sets().is_empty(), "the position there is not read");
    rig.press(|core| core.set_symbol(CHART));
    rig.say(step());
    rig.after(1_000);
    let filled = report(&sent, OrderStatus::Filled, 2);
    rig.answer(&[filled], position(2), true);
    rig.after(0);
    assert_eq!((rig.sets().len(), last_set(&rig).quantity), (1, dec(2)));
}

#[test]
fn a_chart_that_leaves_a_stop_beside_a_close_says_it_may_open_a_position() {
    let (mut rig, _) = protected(1, stop_only());
    close(&mut rig, CloseAmount::All);
    let events = rig.press(|core| core.set_symbol(OTHER_CHART));
    assert!(says(&events, STOP_BEHIND), "{events:?}");
}

#[test]
fn a_chart_that_leaves_a_working_stop_says_nothing_of_it() {
    let (mut rig, _) = protected(2, stop_only());
    let events = rig.press(|core| core.set_symbol(OTHER_CHART));
    assert!(!says(&events, STOP_AWAY));
    assert!(cancelled(&rig).is_empty());
}

/// Told to end, the plugin takes nothing more, so no set may be in doubt for it: a
/// hand is refused, and the set an entry is owed goes in the next session.
#[test]
fn a_set_waits_for_the_next_session_while_this_one_ends() {
    for by_hand in [true, false] {
        let mut rig = holding(if by_hand { 2 } else { 0 });
        if by_hand {
            rig.core.hold_exits(true);
            let events = rig.press(|core| core.amend_bracket(BracketTarget::Position, stop_only()));
            assert_eq!(blocked(&events), Some(SET_ENDING));
        } else {
            let (_, sent) = rig.submit(buy(2, stop_only()));
            rig.core.hold_exits(true);
            rig.order(report(&sent, OrderStatus::Filled, 2));
            state(&mut rig, position(2));
        }
        assert!(
            rig.sets().is_empty() && rig.in_doubt().is_empty(),
            "by hand {by_hand}"
        );
        rig.reconnect(0, LOGIN);
        rig.core.hold_exits(false);
        rig.snapshot(2);
        rig.after(0);
        assert_eq!(rig.sets().len(), usize::from(!by_hand), "by hand {by_hand}");
        assert!(rig.in_doubt().is_empty(), "by hand {by_hand}");
    }
}

#[test]
fn a_press_after_a_target_that_would_not_cancel_sends_the_stop_alone() {
    for refused in [true, false] {
        let (mut rig, set) = protected(2, both());
        assert!(rig.core.stops_rest_at_broker(), "refused: {refused}");
        let sent = close(&mut rig, CloseAmount::Partial(dec(1)));
        rig.order(report(&sent, OrderStatus::Filled, 1));
        rig.next_snapshot_of(&rows(&set, OrderStatus::Working), 1);
        rig.after(GRACE_MS);
        if refused {
            let (request, _) = rig.cancels()[0].clone();
            rig.say(PluginToHostMsg::RequestResult {
                request,
                ok: false,
                reason: None,
                text: None,
            });
        } else {
            rig.wait_out();
        }
        rig.order(leg(&set, OrderRole::Stop, OrderStatus::Cancelled, 0));
        assert!(!rig.core.stops_rest_at_broker(), "refused: {refused}");
        let before = (rig.cancels().len(), rig.sets().len());
        let events = rig.press(PluginCore::protect_again);
        assert!(events.is_empty(), "refused: {refused}: {events:?}");
        assert_eq!((rig.cancels().len(), rig.sets().len() - 1), before);
        let sent = last_set(&rig);
        assert_eq!((sent.quantity, sent.target_id), (dec(1), None));
    }
}
