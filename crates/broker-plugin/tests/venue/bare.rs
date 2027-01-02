//! A position no stop order covers is said, and nothing is sent for it.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{
    CLOSE_LAST_SEEN, CLOSE_NO_STOP, CLOSE_PAIR, CLOSE_POSITION_NOT_KNOWN, CLOSE_STOP_NOT_KNOWN,
    CLOSE_UNSETTLED, NO_STOP_NO_LINK, NO_STOP_ORDER, STOP_COMING, STOP_NOT_KNOWN,
    STOP_SHORT as SHORT,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    OrderKind, OrderReport, OrderSide, OrderStatus, PluginToHostMsg, PositionReport,
};
use quantick_trading::{Bracket, CloseAmount, OrderIntent, RejectReason, VenueEvent};

use crate::protect::{STOP, both, entered, holding, leg, protected, set_levels};
use crate::rig::{
    CHART, LOGIN, OTHER_CHART, Rig, account, broker_link, dec, foreign, no_net, position, report,
};

/// `ms` with a plugin that stays heard: how often each of `sentence` was toasted.
fn toasts(rig: &mut Rig, sentence: &str) -> usize {
    let mut events = Vec::new();
    for _ in 0..10 {
        events.extend(rig.say(PluginToHostMsg::Pong { seq: 0 }));
        events.extend(rig.after(500));
    }
    let said = |event: &&VenueEvent| matches!(event, VenueEvent::Rejected(RejectReason::Blocked(said)) if *said == sentence);
    events.iter().filter(said).count()
}

fn full(rig: &Rig) -> Option<String> {
    rig.core.stop_trouble_in_full()
}

fn begins(rig: &Rig, sentence: &str) -> bool {
    full(rig).is_some_and(|said| said.starts_with(sentence))
}

/// What left that creates, changes or removes an order.
fn sent(rig: &Rig) -> [usize; 5] {
    [
        rig.placed().len(),
        rig.sets().len(),
        rig.cancels().len(),
        rig.amends().len(),
        rig.flattens().len(),
    ]
}

fn stop_only() -> Bracket {
    Bracket::whole(Some(dec(STOP)), None)
}

/// An entry of two bought with its stop, and filled: the set has left, unanswered.
fn filled_with_a_stop() -> Rig {
    let mut rig = holding(0);
    let entry = OrderIntent::market(Side::Buy, dec(2)).with_bracket(stop_only());
    let (_, placed) = rig.submit(entry);
    rig.order(report(&placed, OrderStatus::Filled, 2));
    assert_eq!(rig.sets().len(), 1);
    rig
}

#[test]
fn a_bare_position_after_a_restart_is_said_toasted_once_and_holds_nothing_back() {
    let mut rig = holding(2);
    assert_eq!(full(&rig).as_deref(), Some(NO_STOP_ORDER));
    assert_eq!(rig.core.stop_trouble(), None);
    assert_eq!(rig.core.entry_block(), None);
    assert!(!rig.core.has_stop_to_set_again());
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 1);
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 0);
    assert_eq!(sent(&rig), [0; 5]);
    rig.press(|core| core.close(CloseAmount::All));
    assert_eq!(sent(&rig), [1, 0, 0, 0, 0], "the exit goes");
}

#[test]
fn a_position_held_without_a_stop_on_purpose_is_toasted_once() {
    let mut rig = holding(0);
    let buy = || OrderIntent::market(Side::Buy, dec(1));
    let (_, placed) = rig.submit(buy());
    rig.order(report(&placed, OrderStatus::Filled, 1));
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 1);
    // Added to, the chart away and back, and a line that disagrees for a moment.
    rig.next_snapshot(1);
    assert_eq!(rig.core.entry_block(), None);
    let (_, placed) = rig.submit(buy());
    rig.order(report(&placed, OrderStatus::Filled, 1));
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 0);
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.press(|core| core.set_symbol(CHART));
    rig.next_snapshot(2);
    assert_eq!(full(&rig).as_deref(), Some(NO_STOP_ORDER));
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 0);
    rig.say(PluginToHostMsg::PositionReport(position(3)));
    assert_eq!(full(&rig).as_deref(), Some(STOP_NOT_KNOWN));
    rig.next_snapshot(3);
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 0);
    assert_eq!(sent(&rig), [2, 0, 0, 0, 0]);
}

#[test]
fn a_lost_link_says_no_stop_and_a_reconnect_says_not_known_until_read() {
    let mut rig = holding(2);
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 1);
    rig.say(broker_link(false));
    assert_eq!(full(&rig).as_deref(), Some(NO_STOP_NO_LINK));
    assert_eq!(toasts(&mut rig, NO_STOP_NO_LINK), 1);
    rig.hear(ExecEvent::Disconnected);
    assert_eq!(full(&rig).as_deref(), Some(NO_STOP_NO_LINK));
    rig.connect(LOGIN);
    assert_eq!(full(&rig).as_deref(), Some(STOP_NOT_KNOWN));
    rig.next_snapshot(2);
    assert_eq!(full(&rig).as_deref(), Some(NO_STOP_ORDER));
    assert_eq!(
        toasts(&mut rig, NO_STOP_ORDER),
        1,
        "again after a reconnect"
    );
    assert_eq!(sent(&rig), [0; 5]);
}

#[test]
fn what_is_not_known_is_never_said_as_no_stop() {
    // Not read at all: nothing is shown to speak of.
    let mut unread = Rig::unconnected(crate::rig::config());
    unread.connect(LOGIN);
    assert_eq!(full(&unread), None);
    // Unknown position: its own sentence says so.
    let mut unknown = holding(2);
    unknown.say(PluginToHostMsg::PositionReport(no_net()));
    assert_eq!(full(&unknown), None);
    // Inferred, with the link and without it.
    let mut inferred = Rig::unconnected(crate::rig::config());
    inferred.connect(LOGIN);
    let line = PositionReport {
        inferred: true,
        ..position(2)
    };
    inferred.answer(&[], line, true);
    assert_eq!(full(&inferred).as_deref(), Some(STOP_NOT_KNOWN));
    assert_eq!(toasts(&mut inferred, STOP_NOT_KNOWN), 0);
    inferred.say(broker_link(false));
    assert_eq!(full(&inferred).as_deref(), Some(STOP_NOT_KNOWN));
    inferred.say(account(LOGIN));
    assert_eq!(sent(&inferred), [0; 5]);
}

#[test]
fn a_stop_placed_outside_is_a_stop() {
    let row = |kind| OrderReport {
        kind,
        side: OrderSide::Sell,
        ..foreign("7001", OrderStatus::Working)
    };
    for (kind, said) in [
        (OrderKind::Stop, None),
        (OrderKind::Limit, Some(NO_STOP_ORDER)),
    ] {
        let mut rig = Rig::unconnected(crate::rig::config());
        rig.connect(LOGIN);
        rig.answer(&[row(kind)], position(2), true);
        assert_eq!(full(&rig).as_deref(), said, "{kind:?}");
    }
}

#[test]
fn the_wait_between_a_fill_and_its_stop_is_no_alarm() {
    let mut rig = filled_with_a_stop();
    assert!(begins(&rig, STOP_COMING), "{:?}", full(&rig));
    let set = rig.sets()[0].clone();
    rig.order(leg(
        &set,
        quantick_plugin_protocol::OrderRole::Stop,
        OrderStatus::Working,
        0,
    ));
    assert_eq!(full(&rig), None);
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 0);
    // It rests at the broker: a lost link takes nothing of that back.
    rig.say(broker_link(false));
    assert_eq!(full(&rig), None);
}

#[test]
fn an_owed_stop_is_never_on_its_way_while_the_link_is_down() {
    for drop in [
        ExecEvent::Message(Box::new(broker_link(false))),
        ExecEvent::Disconnected,
    ] {
        let mut rig = filled_with_a_stop();
        let before = sent(&rig);
        rig.hear(drop.clone());
        assert!(begins(&rig, NO_STOP_NO_LINK), "{drop:?}: {:?}", full(&rig));
        assert_eq!(toasts(&mut rig, STOP_COMING), 0, "{drop:?}");
        assert_eq!(sent(&rig), before, "{drop:?}");
    }
}

const NO_LINK: &str = "THIS POSITION HAS NO STOP AT THE BROKER as far as known, and no stop can be set now - use the broker's own terminal";

/// A stop of `quantity` that a hand placed at the broker.
fn outside(venue_ref: &str, side: OrderSide, quantity: i64) -> OrderReport {
    OrderReport {
        kind: OrderKind::Stop,
        side,
        quantity: dec(quantity),
        ..foreign(venue_ref, OrderStatus::Working)
    }
}

fn read(rows: &[OrderReport], net: i64) -> Rig {
    let mut rig = Rig::unconnected(crate::rig::config());
    rig.connect(LOGIN);
    rig.answer(rows, position(net), true);
    rig
}

#[test]
fn a_foreign_stop_counts_only_for_what_it_could_close() {
    let sell = |quantity| outside("7001", OrderSide::Sell, quantity);
    let triggered = OrderReport {
        triggered: Some(true),
        ..sell(2)
    };
    let unclear = OrderReport {
        status: OrderStatus::Unknown,
        ..sell(2)
    };
    let part_filled = OrderReport {
        filled: dec(1),
        ..sell(2)
    };
    for (case, rows, said) in [
        (
            "opening side",
            vec![outside("7001", OrderSide::Buy, 2)],
            Some(NO_STOP_ORDER),
        ),
        ("triggered", vec![triggered], Some(NO_STOP_ORDER)),
        ("unknown status", vec![unclear], Some(NO_STOP_ORDER)),
        ("too small", vec![sell(1)], Some(SHORT)),
        ("part filled", vec![part_filled], Some(SHORT)),
        (
            "two of one",
            vec![sell(1), outside("7002", OrderSide::Sell, 1)],
            None,
        ),
        ("larger", vec![sell(3)], None),
    ] {
        assert_eq!(full(&read(&rows, 2)).as_deref(), said, "{case}");
    }
    let mut short = read(&[sell(1)], 2);
    assert_eq!(toasts(&mut short, SHORT), 1);
    assert_eq!(sent(&short), [0; 5]);
}

#[test]
fn a_short_position_without_a_stop_is_said() {
    assert_eq!(full(&read(&[], -2)).as_deref(), Some(NO_STOP_ORDER));
    let sell = outside("7001", OrderSide::Sell, 2);
    assert_eq!(full(&read(&[sell], -2)).as_deref(), Some(NO_STOP_ORDER));
    let buy = outside("7001", OrderSide::Buy, 2);
    assert_eq!(full(&read(&[buy], -2)), None);
}

#[test]
fn a_target_alone_offers_no_stop_to_set_again() {
    let mut rig = holding(0);
    let bracket = Bracket::whole(None, Some(dec(crate::protect::TARGET)));
    let entry = OrderIntent::market(Side::Buy, dec(2)).with_bracket(bracket);
    let (_, placed) = rig.submit(entry);
    rig.order(report(&placed, OrderStatus::Filled, 2));
    assert_eq!(rig.core.stop_trouble(), None);
    assert!(!rig.core.has_stop_to_set_again());
}

#[test]
fn a_lost_broker_link_does_not_say_that_nothing_can_be_sent() {
    let mut rig = holding(2);
    rig.say(broker_link(false));
    assert_eq!(full(&rig).as_deref(), Some(NO_LINK));
}

#[test]
fn a_position_that_turns_round_is_toasted_again() {
    let mut rig = holding(2);
    assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 1);
    // One order takes two bought to one sold, and another back, never flat.
    for (side, net) in [(Side::Sell, -1), (Side::Buy, 2)] {
        let (_, placed) = rig.submit(OrderIntent::market(side, dec(3)));
        rig.order(report(&placed, OrderStatus::Filled, 3));
        rig.next_snapshot(net);
        assert_eq!(rig.net(), dec(net));
        assert_eq!(toasts(&mut rig, NO_STOP_ORDER), 1, "turned to {net}");
    }
}

/// The stop of `filled_with_a_stop`, reported as `status`.
fn stop_as(status: OrderStatus, triggered: bool) -> Rig {
    let mut rig = filled_with_a_stop();
    let set = rig.sets()[0].clone();
    let role = quantick_plugin_protocol::OrderRole::Stop;
    let mut row = leg(&set, role, status, 0);
    row.triggered = triggered.then_some(true);
    rig.order(row);
    rig
}

/// An entry of two at the market with its stop, not filled.
fn entry_in_flight() -> (Rig, quantick_plugin_protocol::OrderPlace) {
    let mut rig = holding(0);
    let entry = OrderIntent::market(Side::Buy, dec(2)).with_bracket(stop_only());
    let (_, placed) = rig.submit(entry);
    (rig, placed)
}

fn limit_entry(filled: i64) -> Rig {
    let mut rig = holding(0);
    let limit = OrderIntent::limit(Side::Buy, dec(2), dec(crate::rig::PRICE - 50));
    let (_, placed) = rig.submit(limit);
    let status = match filled {
        0 => OrderStatus::Working,
        _ => OrderStatus::PartiallyFilled,
    };
    rig.order(report(&placed, status, filled));
    if filled > 0 {
        rig.say(PluginToHostMsg::PositionReport(position(filled)));
    }
    rig
}

fn lost(mut rig: Rig) -> Rig {
    rig.hear(ExecEvent::Disconnected);
    rig
}

fn away(mut rig: Rig) -> Rig {
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig
}

#[test]
fn a_close_says_each_stop_the_broker_is_not_known_to_hold_and_nothing_else() {
    let none = Some(CLOSE_NO_STOP);
    let mut cancel_sent = protected(2, stop_only()).0;
    set_levels(&mut cancel_sent, Bracket::none());
    assert_eq!(cancel_sent.cancels().len(), 1);
    let mut unknown = holding(2);
    unknown.say(PluginToHostMsg::PositionReport(no_net()));
    let (mut refused, placed) = entry_in_flight();
    refused.order(report(&placed, OrderStatus::Rejected, 0));
    let sell = |quantity| outside("7001", OrderSide::Sell, quantity);
    let cancel = || {
        let mut rig = protected(2, stop_only()).0;
        set_levels(&mut rig, Bracket::none());
        rig
    };
    let mut cancel_unanswered = cancel();
    cancel_unanswered.wait_out();
    let mut cancel_refused = cancel();
    let request = cancel_refused.cancels()[0].0;
    cancel_refused.result(request, Some("no"));
    let mut partly = holding(0);
    let entry = OrderIntent::market(Side::Buy, dec(5)).with_bracket(stop_only());
    let (_, placed) = partly.submit(entry);
    partly.order(report(&placed, OrderStatus::PartiallyFilled, 2));
    let set = partly.sets()[0].clone();
    for row in crate::protect::rows(&set, OrderStatus::Working) {
        partly.order(row);
    }
    let mut plain = holding(0);
    plain.submit(OrderIntent::market(Side::Buy, dec(2)));
    let mut not_taken = holding(0);
    not_taken.say(PluginToHostMsg::PositionReport(position(2)));
    for (case, rig, said) in [
        ("flat", holding(0), None),
        ("resting limit", limit_entry(0), None),
        ("limit filled in part", limit_entry(1), none),
        ("full own stop", protected(2, stop_only()).0, None),
        ("foreign stop", read(&[sell(2)], 2), None),
        ("short", read(&[sell(1)], 2), none),
        ("no stop", holding(2), none),
        ("on its way", entered(2, stop_only()).0, none),
        ("queued", stop_as(OrderStatus::Queued, false), none),
        ("in doubt", stop_as(OrderStatus::Unknown, false), none),
        ("triggered", stop_as(OrderStatus::Working, true), none),
        ("cancel sent", cancel_sent, none),
        ("cancel unanswered", cancel_unanswered, none),
        ("cancel refused", cancel_refused, None),
        ("market entry filled in part", partly, Some(CLOSE_UNSETTLED)),
        ("plain market entry", plain, Some(CLOSE_UNSETTLED)),
        ("position not taken in", not_taken, Some(CLOSE_LAST_SEEN)),
        ("unlinked pair, stop short", apart_and_short(), none),
        (
            "dead, stop seen working",
            lost(protected(2, stop_only()).0),
            None,
        ),
        (
            "dead, stop unanswered",
            lost(entered(2, stop_only()).0),
            none,
        ),
        ("dead, no stop", lost(holding(2)), none),
        ("unknown position", unknown, Some(CLOSE_STOP_NOT_KNOWN)),
        (
            "entry in flight",
            entry_in_flight().0,
            Some(CLOSE_UNSETTLED),
        ),
        (
            "entry in flight on another contract",
            away(entry_in_flight().0),
            Some(CLOSE_UNSETTLED),
        ),
        ("entry refused", refused, None),
        (
            "other contract, stop",
            away(protected(2, stop_only()).0),
            None,
        ),
        ("unlinked pair", read_apart(), Some(CLOSE_PAIR)),
    ] {
        let words = rig.core.close_warning();
        // Every sentence leads with its contract.
        let tail = words.as_deref().map(|words| {
            let (contract, tail) = words.split_once(": ").expect(case);
            assert!(contract.starts_with(crate::rig::SYMBOL), "{case}: {words}");
            tail
        });
        assert_eq!(tail, said, "{case}");
    }
    for (net, held) in [(2, "long"), (-2, "short")] {
        let said = read(&[], net).core.close_warning().expect(held);
        assert!(said.contains(&format!(" ({held}): ")), "{said}");
    }
    let away = away(holding(2));
    let said = format!("{}: {CLOSE_LAST_SEEN}", crate::rig::SYMBOL);
    assert_eq!(away.core.close_warning(), Some(said));
    assert_eq!(sent(&away), [0; 5]);
}

/// The pair of `read_apart` on a position that grew past it.
fn apart_and_short() -> Rig {
    let mut rig = read_apart();
    rig.say(PluginToHostMsg::PositionReport(position(3)));
    let (_, set) = protected(2, both());
    let mut rows = crate::protect::rows(&set, OrderStatus::Working);
    for (row, id) in rows.iter_mut().zip(["old-7", "old-9"]) {
        row.id = Some(id.to_owned());
    }
    rig.next_snapshot_of(&rows, 3);
    rig
}

/// A stop and a target an earlier run sent, each on its own.
fn read_apart() -> Rig {
    let (_, set) = protected(2, both());
    let mut rows = crate::protect::rows(&set, OrderStatus::Working);
    for (row, id) in rows.iter_mut().zip(["old-7", "old-9"]) {
        row.id = Some(id.to_owned());
    }
    let mut rig = Rig::unconnected(crate::rig::config());
    rig.connect(LOGIN);
    rig.say(crate::protect::step());
    rig.answer(&rows, position(2), true);
    rig.after(0);
    assert!(rig.core.pair_is_apart());
    rig
}

/// `rig` with its entry filled while the chart shows the other contract.
fn fills_away((mut rig, placed): (Rig, quantick_plugin_protocol::OrderPlace)) -> Rig {
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.order(report(&placed, OrderStatus::Filled, 2));
    rig
}

/// The words of a close, behind the contract.
fn held(rig: &Rig) -> Option<String> {
    let words = rig.core.close_warning()?;
    let said = words.strip_prefix(&format!("{}: ", crate::rig::SYMBOL));
    Some(said.unwrap_or(&words).to_owned())
}

/// Long 2 with its stop, and a limit on `side` resting beside it.
fn with_a_limit(side: Side, quantity: i64) -> (Rig, [OrderReport; 2]) {
    let (mut rig, set) = protected(2, stop_only());
    let price = crate::rig::PRICE + if side == Side::Buy { -50 } else { 50 };
    let (_, placed) = rig.submit(OrderIntent::limit(side, dec(quantity), dec(price)));
    rig.order(report(&placed, OrderStatus::Working, 0));
    let stop = crate::protect::rows(&set, OrderStatus::Working).remove(0);
    (rig, [stop, report(&placed, OrderStatus::Filled, quantity)])
}

fn limit_fills_away(side: Side, quantity: i64) -> Rig {
    let (rig, [_, fill]) = with_a_limit(side, quantity);
    let mut rig = away(rig);
    rig.order(fill);
    rig
}

/// Long 4 with no stop, and 2 of it sold away by a limit. The net of 2 comes
/// inferred after the fill, or stated before it.
fn half_sold_away(inferred: bool) -> Rig {
    let mut rig = holding(4);
    let limit = OrderIntent::limit(Side::Sell, dec(2), dec(crate::rig::PRICE + 50));
    let (_, placed) = rig.submit(limit);
    rig.order(report(&placed, OrderStatus::Working, 0));
    let mut rig = away(rig);
    let net = PluginToHostMsg::PositionReport(PositionReport {
        inferred,
        ..position(2)
    });
    let fill = report(&placed, OrderStatus::Filled, 2);
    if inferred {
        rig.order(fill);
        rig.say(net);
    } else {
        rig.say(net);
        rig.order(fill);
    }
    rig
}

fn stop_fills_away() -> Rig {
    let (rig, set) = protected(2, stop_only());
    let mut rig = away(rig);
    let role = quantick_plugin_protocol::OrderRole::Stop;
    rig.order(leg(&set, role, OrderStatus::Filled, 2));
    rig
}

/// A limit that fills on the chart shown, after the position was taken as said.
fn counted_add() -> Rig {
    let (rig, [stop, fill]) = with_a_limit(Side::Buy, 1);
    let mut rig = away(rig);
    rig.press(|core| core.set_symbol(CHART));
    let resting = OrderReport {
        status: OrderStatus::Working,
        filled: dec(0),
        avg_price: None,
        ..fill.clone()
    };
    rig.next_snapshot_of(&[stop, resting], 2);
    rig.order(fill);
    rig
}

/// The net that has the fill comes before the fill. The chart leaves at once, or
/// after the next list.
fn net_first(read_since: bool) -> Rig {
    let (mut rig, placed) = entry_in_flight();
    rig.say(PluginToHostMsg::PositionReport(position(2)));
    rig.order(report(&placed, OrderStatus::Filled, 2));
    let set = rig.sets()[0].clone();
    let rows = crate::protect::rows(&set, OrderStatus::Working);
    for row in rows.clone() {
        rig.order(row);
    }
    if read_since {
        rig.next_snapshot_of(&rows, 2);
    }
    away(rig)
}

#[test]
fn a_close_holds_for_a_fill_the_broker_said_no_net_for() {
    let last_seen = Some(CLOSE_LAST_SEEN);
    let mut limit = holding(0);
    let intent = OrderIntent::limit(Side::Buy, dec(2), dec(crate::rig::PRICE - 50));
    let (_, placed) = limit.submit(intent);
    limit.order(report(&placed, OrderStatus::Working, 0));
    let left_before_the_line = away(filled_with_a_stop());
    let mut said_flat = fills_away(entry_in_flight());
    said_flat.say(PluginToHostMsg::PositionReport(position(0)));
    let mut inferred = fills_away(entry_in_flight());
    inferred.say(PluginToHostMsg::PositionReport(PositionReport {
        inferred: true,
        ..position(0)
    }));
    let cases = [
        ("inferred flat since", inferred, last_seen),
        (
            "add beyond the stop",
            limit_fills_away(Side::Buy, 1),
            last_seen,
        ),
        (
            "a limit closed it away",
            limit_fills_away(Side::Sell, 2),
            None,
        ),
        ("the stop filled away", stop_fills_away(), last_seen),
        (
            "inferred net after an exit",
            half_sold_away(true),
            last_seen,
        ),
        (
            "stated net before the exit",
            half_sold_away(false),
            last_seen,
        ),
        ("add already counted, shown", counted_add(), last_seen),
        ("net before the fill, left", net_first(false), last_seen),
        ("net before the fill, read since", net_first(true), None),
        ("filled away", fills_away(entry_in_flight()), last_seen),
        ("limit filled away", fills_away((limit, placed)), last_seen),
        ("left before the net", left_before_the_line, last_seen),
        ("the broker said flat since", said_flat, None),
    ];
    let said = cases.each_ref().map(|(case, rig, _)| (*case, held(rig)));
    let wanted = cases
        .each_ref()
        .map(|(case, _, said)| (*case, said.map(str::to_owned)));
    assert_eq!(said, wanted);
}

#[test]
fn a_close_holds_for_a_position_never_known() {
    let mut rig = Rig::unconnected(crate::rig::config());
    rig.connect(LOGIN);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    let said = held(&rig);
    assert_eq!(said.as_deref(), Some(CLOSE_POSITION_NOT_KNOWN));
}

#[test]
fn a_cancel_never_answered_is_settled_only_by_a_later_list() {
    let (mut rig, set) = protected(2, stop_only());
    set_levels(&mut rig, Bracket::none());
    // Asked for before the time-out.
    rig.say(PluginToHostMsg::PositionReport(position(3)));
    let early = *rig.asked().last().expect("asked");
    rig.wait_out();
    rig.cancel(quantick_trading::OrderId(2));
    assert_eq!(rig.cancels().len(), 2);
    let request = rig.cancels()[1].0;
    rig.result(request, Some("no such order"));
    let bare = |rig: &Rig| held(rig).is_some_and(|said| said.ends_with(CLOSE_NO_STOP));
    assert!(bare(&rig), "a second cancel settles nothing");
    let rows = crate::protect::rows(&set, OrderStatus::Working);
    rig.answer_to(early, crate::rig::SYMBOL, &rows, position(2), true);
    assert!(bare(&rig), "a list asked for before the time-out");
    rig.after(1_000);
    rig.answer(&rows, position(2), false);
    assert!(bare(&rig), "an incomplete list");
    rig.next_snapshot_of(&rows, 2);
    assert_eq!(rig.core.close_warning(), None);
}

#[test]
fn a_close_says_an_unlinked_pair_on_a_contract_left() {
    let rig = away(read_apart());
    assert_eq!(held(&rig).as_deref(), Some(CLOSE_PAIR));
}

#[test]
fn a_fill_after_the_chart_left_gets_its_stop_on_return_only() {
    let (mut rig, placed) = entry_in_flight();
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.order(report(&placed, OrderStatus::Filled, 2));
    rig.after(1_000);
    rig.wait_out();
    assert_eq!(rig.sets().len(), 0);
    rig.press(|core| core.set_symbol(CHART));
    rig.next_snapshot(2);
    assert_eq!(rig.sets().len(), 1);
}
