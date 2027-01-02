//! The rule for an exit: sent once, one at a time, sized when it leaves, held by no
//! gate of an entry, and never called done before the broker stated the position.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{
    CANCEL_NOT_SENT, CLOSE_COVERED, CLOSE_FLAT, CLOSE_INFERRED_FLAT, CLOSE_NOT_SENT,
    CLOSE_SETTLING, CLOSE_TURNED, CLOSE_UNKNOWN, EXIT_ALREADY, FLATTEN_BLIND, FLATTEN_COVERED,
    FLATTEN_RUNS, HALT_OWED, NO_ACCOUNT_TO_CLOSE, NO_STOP_ORDER, NOTHING_SENT, OTHER_ACCOUNT,
    REVERSE_CUT, SESSION_ENDING, UNMAPPED_EXIT, WAIT_MS,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    EntryGate, HostToPluginMsg, MarginMode, OrderKind, OrderPlace, OrderReport, OrderRole,
    OrderSide, OrderStatus, PluginToHostMsg, PositionReport, RefusalReason, TradeMode,
};
use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    CloseAmount, LinkState, OrderIntent, RejectReason, TradeOrigin, VenueEvent, VenueNotice,
};

use crate::rig::{
    LOGIN, OTHER_CHART, PRICE, Rig, SYMBOL, account, account_name, account_of, blocked,
    broker_link, closing, config, dec, exits_said, foreign, gate, no_net, position, refused,
    report, said,
};

const QUEUED: &VenueNotice = &VenueNotice::ExitWaits;
const SECOND_CLOSE: &VenueNotice = &VenueNotice::SecondClose;
const MAY_BE_CLOSED: &VenueNotice = &VenueNotice::CloseWhileChanging;
const MAY_BE_OPEN: &str = "THE POSITION MAY STILL BE OPEN, and its stop may be gone";

fn long(net: i64) -> Rig {
    Rig::open(config(), net)
}

fn close(rig: &mut Rig, amount: CloseAmount) -> Vec<VenueEvent> {
    rig.press(|core| core.close(amount))
}

fn flatten(rig: &mut Rig) -> Vec<VenueEvent> {
    rig.press(|core| core.flatten())
}

fn part(quantity: i64) -> CloseAmount {
    CloseAmount::Partial(dec(quantity))
}

/// The closes that left, as signed sizes.
fn closes(rig: &Rig) -> Vec<i64> {
    let signed = |order: OrderPlace| {
        let size = i64::try_from(order.quantity).unwrap();
        match order.side {
            OrderSide::Buy => size,
            OrderSide::Sell => -size,
        }
    };
    (rig.placed().into_iter())
        .filter(|order| order.role == OrderRole::Close)
        .map(signed)
        .collect()
}

/// The number of the newest flatten.
fn number(rig: &Rig) -> u64 {
    rig.flattens().last().expect("a flatten left").0
}

/// The plugin infers `net`.
fn inferred(net: i64) -> PositionReport {
    PositionReport {
        inferred: true,
        ..position(net)
    }
}

fn dropped(events: &[VenueEvent]) -> usize {
    said(events, |notice| matches!(notice, VenueNotice::ExitDropped))
}

/// A close of the whole position, sent and filled, whose position nobody read yet.
fn closed_unread(net: i64) -> Rig {
    let mut rig = long(net);
    close(&mut rig, CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Filled, net));
    rig
}

// --- sent once, for what is open ------------------------------------------

#[test]
fn a_close_leaves_against_what_is_open_and_for_no_more() {
    for (net, amount, sent) in [
        (3, CloseAmount::All, -3),
        (3, part(2), -2),
        (3, part(5), -3),
        (-3, CloseAmount::All, 3),
    ] {
        let mut rig = long(net);
        assert_eq!(close(&mut rig, amount), []);
        assert_eq!(closes(&rig), [sent], "{net} open, {amount:?}");
        let order = rig.placed().pop().unwrap();
        assert_eq!(order.kind, OrderKind::Market);
        assert_eq!(order.account, account_name(LOGIN));
        assert_eq!(rig.core.closes_in_flight(), 1);
    }
}

#[test]
fn a_close_that_would_reduce_nothing_is_not_sent() {
    let mut flat = Rig::ready();
    let events = close(&mut flat, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_FLAT));
    let mut infers = Rig::ready();
    infers.after(1_000);
    infers.core.ask();
    infers.after(0);
    infers.answer(&[], inferred(0), true);
    let events = close(&mut infers, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_INFERRED_FLAT));
    assert!(infers.core.position_inferred());
    assert!(flat.placed().is_empty() && infers.placed().is_empty());
}

#[test]
fn a_flatten_is_one_message_under_a_number_never_used_before() {
    let mut rig = long(2);
    assert_eq!(flatten(&mut rig), []);
    let sent = rig.flattens();
    let [(request, account, symbol)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!((account, symbol.as_str()), (&account_name(LOGIN), SYMBOL));
    assert!(rig.placed().is_empty(), "the plugin places the closes");
    assert!(!rig.asked().contains(request));

    let mut late = long(2);
    late.after(5_000);
    flatten(&mut late);
    assert!(number(&late) > u64::try_from(late.now_ms).unwrap());
}

#[test]
fn nothing_but_a_press_sends_a_second_flatten() {
    let mut rig = long(2);
    flatten(&mut rig);
    for _ in 0..4 {
        rig.after(WAIT_MS);
        rig.reconnect(100, LOGIN);
        rig.snapshot(2);
        rig.say(account(LOGIN + 1));
        rig.say(account(LOGIN));
        rig.next_snapshot(2);
    }
    assert_eq!(rig.flattens().len(), 1);
    assert!(closes(&rig).is_empty());
    flatten(&mut rig);
    let numbers: Vec<u64> = rig.flattens().iter().map(|sent| sent.0).collect();
    assert!(numbers.len() == 2 && numbers[1] > numbers[0], "{numbers:?}");
}

// --- one at a time --------------------------------------------------------

#[test]
fn the_next_exit_waits_for_the_answer_then_the_orders_then_the_position() {
    let mut rig = long(3);
    flatten(&mut rig);
    let first = number(&rig);
    assert_eq!(exits_said(&flatten(&mut rig)), [QUEUED]);
    assert!(rig.core.exit_waits());
    let id = format!("flatten-{first}");
    rig.order(closing(&id, OrderStatus::Working, 3, 0));
    let working = [closing(&id, OrderStatus::Working, 3, 0)];
    rig.core.ask();
    rig.next_snapshot_of(&working, 3);
    assert_eq!(rig.flattens().len(), 1, "not answered");
    rig.flattened(first);
    rig.core.ask();
    rig.next_snapshot_of(&working, 3);
    assert_eq!(rig.flattens().len(), 1, "its order can still trade");
    rig.order(closing(&id, OrderStatus::Filled, 3, 3));
    assert_eq!(
        rig.flattens().len(),
        1,
        "the position was not read after it"
    );
    rig.next_snapshot(0);
    assert_eq!(rig.flattens().len(), 2);
    assert!(!rig.core.exit_waits());
}

#[test]
fn a_snapshot_asked_for_before_the_exit_was_over_does_not_finish_it() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let sent = rig.placed().pop().unwrap();
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    let early = *rig.asked().last().unwrap();
    rig.order(report(&sent, OrderStatus::Filled, 1));
    close(&mut rig, part(1));
    rig.answer_to(early, SYMBOL, &[], position(2), true);
    assert_eq!(closes(&rig), [-1]);
    rig.next_snapshot(2);
    assert_eq!(closes(&rig), [-1, -1]);
}

#[test]
fn six_seconds_after_the_latest_exit_the_next_goes_with_a_warning() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    rig.after(2_000);
    close(&mut rig, part(1));
    rig.say(PluginToHostMsg::Pong { seq: 0 });
    let events = rig.after(WAIT_MS - 2_001);
    assert!(exits_said(&events).is_empty());
    assert_eq!(closes(&rig), [-1]);
    let events = rig.after(1);
    assert_eq!(closes(&rig), [-1, -1]);
    assert_eq!(exits_said(&events), [SECOND_CLOSE]);
    // Counted anew from there.
    rig.say(PluginToHostMsg::Pong { seq: 0 });
    close(&mut rig, part(1));
    rig.after(WAIT_MS - 1);
    assert_eq!(closes(&rig).len(), 2);
    rig.say(PluginToHostMsg::Pong { seq: 0 });
    rig.after(1);
    assert_eq!(closes(&rig).len(), 3);
}

#[test]
fn one_exit_waits_and_only_a_flatten_takes_the_place_of_a_close() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    close(&mut rig, part(1));
    let other = close(&mut rig, CloseAmount::All);
    assert_eq!(blocked(&other), Some(EXIT_ALREADY));
    assert_eq!(exits_said(&flatten(&mut rig)), [QUEUED]);
    for again in [flatten(&mut rig), close(&mut rig, part(1))] {
        assert_eq!(blocked(&again), Some(EXIT_ALREADY));
    }
    rig.wait_out();
    assert_eq!((closes(&rig).len(), rig.flattens().len()), (1, 1));
}

#[test]
fn a_waiting_close_is_sized_when_it_leaves() {
    let mut rig = long(3);
    close(&mut rig, part(2));
    let sent = rig.placed().pop().unwrap();
    close(&mut rig, CloseAmount::All);
    rig.order(report(&sent, OrderStatus::Filled, 2));
    rig.next_snapshot(1);
    assert_eq!(closes(&rig), [-2, -1]);
}

#[test]
fn a_waiting_close_with_nothing_left_to_close_is_said_and_not_sent() {
    let mut rig = closed_unread(2);
    close(&mut rig, CloseAmount::All);
    let events = rig.next_snapshot(0);
    assert_eq!(blocked(&events), Some(CLOSE_FLAT));
    assert_eq!(closes(&rig), [-2]);
}

#[test]
fn exits_of_two_symbols_do_not_wait_for_each_other() {
    let mut rig = long(2);
    flatten(&mut rig);
    rig.press(|core| core.set_symbol(OTHER_CHART));
    flatten(&mut rig);
    assert_eq!(rig.flattens().len(), 2);
}

// --- the position after it ------------------------------------------------

/// Answered, its close filled, and the plugin still only infers the position.
fn never_stated() -> (Rig, u64) {
    let mut rig = long(2);
    flatten(&mut rig);
    let request = number(&rig);
    let id = format!("flatten-{request}");
    rig.order(closing(&id, OrderStatus::Filled, 2, 2));
    rig.flattened(request);
    rig.after(1_000);
    rig.answer(&[], inferred(0), true);
    assert_eq!(rig.net(), dec(0));
    (rig, request)
}

#[test]
fn an_inferred_position_finishes_no_flatten_and_a_stated_one_does() {
    let (mut rig, _) = never_stated();
    assert!(rig.core.position_inferred());
    assert_eq!(rig.core.closes_in_flight(), 1, "the lock waits too");
    assert_eq!(rig.core.entry_block(), Some(FLATTEN_RUNS));
    let reads = rig.core.state_reads();
    rig.after(1_000);
    rig.answer(&[], inferred(0), true);
    assert_eq!(rig.core.state_reads(), reads);
    rig.next_snapshot(0);
    assert_eq!(rig.core.entry_block(), None);
    assert_eq!(rig.core.closes_in_flight(), 0);
    assert_eq!(rig.core.state_reads(), reads + 1);
    assert!(!rig.core.position_inferred());
    assert!(rig.unsent().is_empty());
}

#[test]
fn a_position_never_stated_is_said_after_six_seconds_and_a_stated_one_opens_entries() {
    let (mut rig, request) = never_stated();
    rig.wait_out();
    let text = rig.unsent().join(" ");
    assert!(text.contains("has not stated the position"), "{text}");
    assert_eq!(rig.in_doubt(), [format!("flatten {request}")]);
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    rig.next_snapshot(0);
    assert_eq!(rig.core.entry_block(), None);
    assert!(rig.unsent().is_empty(), "flat, and its own fill shows why");
}

#[test]
fn a_position_never_stated_lets_the_trader_open_entries_and_exits_go_on() {
    let (mut rig, _) = never_stated();
    flatten(&mut rig);
    assert_eq!(rig.flattens().len(), 1);
    rig.wait_out();
    assert_eq!(rig.flattens().len(), 2, "the wait has an end");

    let (mut rig, _) = never_stated();
    rig.wait_out();
    rig.acknowledge();
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn an_unknown_position_sizes_no_close_and_holds_no_flatten() {
    let mut rig = long(2);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    let events = close(&mut rig, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_UNKNOWN));
    flatten(&mut rig);
    assert_eq!(rig.unsent(), [FLATTEN_BLIND]);
    assert!(closes(&rig).is_empty());
    assert_eq!(rig.flattens().len(), 1);
}

#[test]
fn a_position_that_becomes_unknown_drops_a_waiting_close_and_no_flatten() {
    let mut rig = long(2);
    close(&mut rig, part(1));
    close(&mut rig, part(1));
    let events = rig.say(PluginToHostMsg::PositionReport(no_net()));
    assert_eq!(dropped(&events), 1);
    assert!(!rig.core.exit_waits());
    flatten(&mut rig);
    let events = rig.say(PluginToHostMsg::PositionReport(no_net()));
    assert_eq!(dropped(&events), 0);
    rig.wait_out();
    assert_eq!((closes(&rig).len(), rig.flattens().len()), (1, 1));
}

#[test]
fn a_position_not_read_since_the_link_was_lost_sizes_no_close() {
    let mut rig = long(2);
    rig.reconnect(100, LOGIN);
    assert_eq!(rig.core.link_state(), LinkState::Lost);
    assert_eq!(blocked(&close(&mut rig, part(1))), Some(CLOSE_UNKNOWN));
    rig.snapshot(2);
    close(&mut rig, part(1));
    assert_eq!(closes(&rig), [-1]);
}

#[test]
fn an_exit_on_an_inferred_position_says_that_it_may_be_closed_already() {
    let infers = || {
        let mut rig = long(2);
        rig.core.ask();
        rig.after(0);
        rig.answer(&[], inferred(2), true);
        rig
    };
    let mut rig = infers();
    assert_eq!(exits_said(&close(&mut rig, part(1))), [MAY_BE_CLOSED]);
    let mut rig = infers();
    assert_eq!(exits_said(&flatten(&mut rig)), [MAY_BE_CLOSED]);
}

/// The plugin said that 1 is open, and the fill that took 1 off is not here yet.
#[test]
fn a_close_is_never_larger_than_what_the_plugin_said_last() {
    let mut rig = long(2);
    rig.say(PluginToHostMsg::PositionReport(position(1)));
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-1]);
    let mut rig = long(2);
    rig.say(PluginToHostMsg::PositionReport(position(-1)));
    let events = close(&mut rig, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_SETTLING));
    assert!(closes(&rig).is_empty());
}

// --- no answer ------------------------------------------------------------

#[test]
fn an_unanswered_flatten_blocks_entries_until_its_answer_and_the_position_or_the_trader() {
    let lost = || {
        let mut rig = long(2);
        flatten(&mut rig);
        assert_eq!(rig.core.entry_block(), Some(FLATTEN_RUNS));
        rig.wait_out();
        let text = rig.unsent().join(" ");
        assert!(text.starts_with(MAY_BE_OPEN), "{text}");
        assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
        rig.next_snapshot(2);
        assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
        rig
    };
    let mut rig = lost();
    rig.flattened(number(&rig));
    rig.next_snapshot(2);
    assert_eq!(rig.core.entry_block(), None);
    let mut rig = lost();
    rig.acknowledge();
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn an_acknowledgement_while_a_flatten_is_not_answered_has_to_be_given_again() {
    let mut rig = long(2);
    rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(100)));
    rig.wait_out();
    assert_eq!(rig.in_doubt().len(), 1);
    flatten(&mut rig);
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_doubts(shown), Err(FLATTEN_RUNS));
    assert_eq!(rig.in_doubt().len(), 1);
    rig.flattened(number(&rig));
    rig.acknowledge();
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn the_end_of_the_session_drops_what_waits_and_doubts_what_was_sent() {
    let mut rig = long(2);
    flatten(&mut rig);
    let request = number(&rig);
    flatten(&mut rig);
    let events = rig.hear(ExecEvent::Disconnected);
    assert_eq!(dropped(&events), 1);
    assert_eq!(rig.in_doubt(), [format!("flatten {request}")]);
    let [line] = &rig.unsent()[..] else {
        panic!("{:?}", rig.unsent());
    };
    for part in [VenueNotice::ExitDropped.to_string().as_str(), MAY_BE_OPEN] {
        assert!(line.contains(part), "{part}: {line}");
    }
    for refused in [flatten(&mut rig), close(&mut rig, CloseAmount::All)] {
        assert_eq!(blocked(&refused), Some(NOTHING_SENT));
    }
    assert_eq!(blocked(&rig.press(|core| core.halt())), Some(HALT_OWED));
    rig.after(WAIT_MS);
    rig.connect(LOGIN);
    rig.snapshot(2);
    // The one sent before, and the kill switch's own, which was owed.
    assert_eq!(rig.flattens().len(), 2);
}

#[test]
fn a_close_with_no_answer_is_an_exit_the_trader_is_told_of() {
    let mut rig = long(2);
    close(&mut rig, CloseAmount::All);
    rig.hear(ExecEvent::Disconnected);
    assert!(!rig.unsent().is_empty());
}

// --- another account ------------------------------------------------------

#[test]
fn a_flatten_stays_with_the_account_it_was_sent_on() {
    let mut rig = long(2);
    flatten(&mut rig);
    let old = number(&rig);
    flatten(&mut rig);
    let events = rig.say(account(LOGIN + 1));
    assert_eq!(dropped(&events), 1);
    rig.after(1_000);
    rig.snapshot(1);
    assert_eq!(rig.core.entry_block(), None, "it holds nothing here");
    flatten(&mut rig);
    let sent = rig.flattens();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].1, account_name(LOGIN + 1));
    rig.flattened(sent[1].0);
    rig.next_snapshot(0);

    rig.say(account(LOGIN));
    rig.next_snapshot(2);
    assert_eq!(rig.in_doubt(), [format!("flatten {old}")]);
    rig.flattened(old);
    rig.next_snapshot(2);
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn a_flatten_refused_for_its_account_is_over_and_said() {
    for changed_first in [false, true] {
        let mut rig = long(2);
        flatten(&mut rig);
        if changed_first {
            rig.say(account(LOGIN + 1));
        }
        let mismatch = Some(RefusalReason::AccountMismatch);
        let request = number(&rig);
        rig.flatten_answer(request, false, &[], mismatch, None);
        let text = rig.unsent().join(" ");
        assert!(text.contains(MAY_BE_OPEN), "{text}");
        assert!(text.contains(OTHER_ACCOUNT), "{text}");
        rig.say(account(LOGIN));
        rig.next_snapshot(2);
        assert_eq!(rig.core.entry_block(), None, "changed {changed_first}");
        assert_eq!(rig.core.closes_in_flight(), 0);
    }
}

#[test]
fn with_no_account_or_no_contract_nothing_leaves_and_that_is_said() {
    let mut rig = long(2);
    rig.hear(refused(Some("exec_account")));
    for events in [flatten(&mut rig), close(&mut rig, part(1))] {
        assert_eq!(blocked(&events), Some(NO_ACCOUNT_TO_CLOSE));
    }
    rig.press(|core| core.set_symbol("PETR4"));
    rig.say(account(LOGIN));
    assert_eq!(blocked(&flatten(&mut rig)), Some(UNMAPPED_EXIT));
    assert!(rig.flattens().is_empty() && closes(&rig).is_empty());
}

#[test]
fn another_symbol_drops_what_waits_and_says_so() {
    let mut rig = long(2);
    close(&mut rig, part(1));
    close(&mut rig, part(1));
    let events = rig.press(|core| core.set_symbol(OTHER_CHART));
    assert_eq!(dropped(&events), 1);
    rig.wait_out();
    assert_eq!(closes(&rig), [-1]);
}

// --- no gate of an entry --------------------------------------------------

type Shut = (&'static str, fn(&mut Rig));

#[test]
fn no_gate_of_an_entry_holds_an_exit() {
    let gates: [Shut; 6] = [
        ("the plugin says no", |rig| {
            rig.say(gate(EntryGate::Blocked));
        }),
        ("the plugin lost its broker", |rig| {
            rig.say(broker_link(false));
        }),
        ("a line nobody could read", |rig| {
            rig.hear(refused(Some("exec_status")));
        }),
        ("an order in doubt", |rig| {
            rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(100)));
            rig.wait_out();
            // Silent since the line before that, it would be lost in the next wait.
            rig.say(PluginToHostMsg::Pong { seq: 0 });
        }),
        ("real money that does not net", |rig| {
            let real = account_of(LOGIN, "example-demo", TradeMode::Real, MarginMode::Hedging);
            rig.say(real);
            rig.next_snapshot(2);
        }),
        ("no price and an expired contract", |_| {}),
    ];
    for (case, shut) in gates {
        let mut settings = config();
        let expires = case.starts_with("no price");
        if expires {
            settings.max_price_gap_percent = Some(dec(1));
            let mapped = settings.symbols.get_mut(crate::rig::CHART).unwrap();
            mapped.until_ms = Some(0);
        }
        let shut_one = || {
            let mut rig = Rig::open(settings.clone(), 2);
            shut(&mut rig);
            assert!(rig.core.entry_block().is_some(), "{case}");
            rig
        };
        let mut rig = shut_one();
        flatten(&mut rig);
        rig.press(|core| core.halt());
        assert_eq!(rig.flattens().len(), 2, "{case}");
        if case.starts_with("the plugin lost") {
            continue; // Its position does not count any more.
        }
        let mut rig = shut_one();
        if case.starts_with("a line") {
            rig.next_snapshot(2);
        }
        close(&mut rig, part(1));
        assert_eq!(closes(&rig), [-1], "{case}");
    }
}

// --- the kill switch ------------------------------------------------------

#[test]
fn the_kill_switch_latches_and_its_flatten_waits_for_nothing() {
    let mut rig = long(2);
    close(&mut rig, part(1));
    close(&mut rig, part(1));
    let events = rig.press(|core| core.halt());
    assert_eq!(exits_said(&events), [SECOND_CLOSE]);
    assert_eq!(rig.flattens().len(), 1);
    assert!(rig.core.halted() && !rig.core.exit_waits());
    assert_eq!(
        rig.core
            .submit(OrderIntent::limit(Side::Buy, dec(1), dec(100))),
        [VenueEvent::Rejected(RejectReason::KillHalted)]
    );
    rig.wait_out();
    assert_eq!(closes(&rig), [-1], "the one that waited is gone");
    rig.core.resume();
    assert!(!rig.core.halted());
}

// --- a reverse ------------------------------------------------------------

#[test]
fn a_reverse_is_one_order_and_the_next_exit_waits_for_it() {
    let mut rig = long(2);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(4)));
    assert_eq!((sent.role, sent.quantity), (OrderRole::Entry, dec(4)));
    assert_eq!(exits_said(&close(&mut rig, part(1))), [QUEUED]);
    rig.order(report(&sent, OrderStatus::Filled, 4));
    rig.next_snapshot(-2);
    assert_eq!(closes(&rig), [1], "against what is open now");
}

#[test]
fn a_reverse_beside_an_exit_loses_its_opening_half() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let sent = rig.placed().pop().unwrap();
    let reverse = OrderIntent::market(Side::Sell, dec(6));
    let events = rig.press(|core| core.submit(reverse));
    assert_eq!(exits_said(&events), [QUEUED]);
    assert_eq!(blocked(&events[1..]), Some(REVERSE_CUT));
    assert_eq!(rig.placed().len(), 1);
    let again = rig.press(|core| core.submit(reverse));
    assert_eq!(blocked(&again), Some(EXIT_ALREADY));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    rig.next_snapshot(2);
    assert_eq!(closes(&rig), [-1, -2]);
    assert_eq!(rig.placed().len(), 2);
}

// --- what the trader reads ------------------------------------------------

#[test]
fn a_flatten_that_did_not_close_all_says_so_until_the_trader_acknowledges_it() {
    let mut rig = long(2);
    flatten(&mut rig);
    let id = format!("flatten-{}", number(&rig));
    let rows = [
        closing(&id, OrderStatus::Unknown, 1, 0),
        foreign("77", OrderStatus::Working),
    ];
    let text = Some("a stop was cancelled too");
    let events = rig.flatten_answer(number(&rig), false, &rows, None, text);
    let rejected = |event: &&VenueEvent| matches!(event, VenueEvent::Rejected(_));
    assert_eq!(events.iter().filter(rejected).count(), 1, "{events:?}");
    let [said] = &rig.unsent()[..] else {
        panic!("{:?}", rig.unsent());
    };
    assert!(said.starts_with(MAY_BE_OPEN));
    for part in [
        "a stop was cancelled too",
        id.as_str(),
        "may still execute",
        "77",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let said = said.to_owned();
    for _ in 0..3 {
        rig.next_snapshot_of(&rows, 2);
        assert_eq!(rig.unsent(), std::slice::from_ref(&said));
    }
    // One press, as the panel makes it.
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_doubts(shown), Ok(()));
    assert_eq!(rig.core.ack_reconcile(shown), Ok(()));
    assert!(rig.core.reconcile_report().mismatches.is_empty());
}

#[test]
fn an_ordinary_flatten_says_nothing_and_a_replaced_one_neither() {
    let mut rig = long(2);
    flatten(&mut rig);
    let first = number(&rig);
    rig.press(|core| core.halt());
    let events = rig.flatten_answer(first, false, &[], None, Some("replaced"));
    assert!(exits_said(&events).is_empty(), "{events:?}");
    rig.next_snapshot(2);
    assert!(rig.unsent().is_empty(), "{:?}", rig.unsent());
    let id = format!("flatten-{}", number(&rig));
    let working = closing(&id, OrderStatus::Working, 2, 0);
    let events = rig.flatten_answer(number(&rig), true, &[working], None, None);
    assert!(exits_said(&events).is_empty(), "{events:?}");
}

// --- what its fills book --------------------------------------------------

#[test]
fn the_closes_of_a_flatten_book_one_round_trip_each_and_only_once() {
    let mut rig = long(3);
    flatten(&mut rig);
    let id = format!("flatten-{}", number(&rig));
    let mut booked = 0;
    for (tag, size) in [(id.clone(), 2), (format!("{id}-2"), 1)] {
        for _ in 0..2 {
            let events = rig.order(closing(&tag, OrderStatus::Filled, size, size));
            let closed = |event: &&VenueEvent| matches!(event, VenueEvent::Closed { .. });
            booked += events.iter().filter(closed).count();
        }
    }
    assert_eq!((booked, rig.net()), (2, dec(0)));
    rig.flattened(number(&rig));
    rig.next_snapshot(0);
    assert_eq!(rig.net(), dec(0));
}

/// The snapshots showed the position gone before the report of the fill came.
#[test]
fn a_close_reported_after_its_position_was_taken_opens_nothing() {
    let mut rig = long(2);
    flatten(&mut rig);
    let id = format!("flatten-{}", number(&rig));
    rig.say(PluginToHostMsg::PositionReport(position(0)));
    rig.next_snapshot(0);
    assert_eq!(rig.net(), dec(0));
    rig.order(closing(&id, OrderStatus::Filled, 2, 2));
    assert_eq!(rig.net(), dec(0));
}

// --- found by a second reader ---------------------------------------------

#[test]
fn a_reverse_pressed_twice_never_turns_into_its_opposite() {
    let mut rig = long(2);
    let reverse = OrderIntent::market(Side::Sell, dec(4));
    let (_, sent) = rig.submit(reverse);
    rig.press(|core| core.submit(reverse));
    rig.order(report(&sent, OrderStatus::Filled, 4));
    let events = rig.next_snapshot(-2);
    assert_eq!(blocked(&events), Some(CLOSE_TURNED));
    assert_eq!(rig.placed().len(), 1);
}

#[test]
fn a_market_order_that_only_closes_is_not_called_half_a_reverse() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let events = rig.press(|core| core.submit(OrderIntent::market(Side::Sell, dec(1))));
    assert_eq!(exits_said(&events), [QUEUED]);
}

/// Bought and sold before either was reported: the sale may close all of it.
#[test]
fn a_close_leaves_out_what_a_market_order_on_its_way_may_take() {
    let mut rig = Rig::ready();
    let (_, bought) = rig.submit(OrderIntent::market(Side::Buy, dec(3)));
    let (_, sold) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&bought, OrderStatus::Filled, 3));
    // The plugin has the sale, and the broker may.
    rig.order(report(&sold, OrderStatus::Working, 0));
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-1]);
    rig.order(report(&sold, OrderStatus::Filled, 2));
    assert_eq!(rig.net(), dec(1));
}

#[test]
fn a_close_that_filled_away_from_the_chart_is_not_said_to_have_closed_nothing() {
    let ends_away = |status, filled| {
        let mut rig = long(2);
        close(&mut rig, CloseAmount::All);
        let sent = rig.placed().pop().unwrap();
        rig.press(|core| core.set_symbol(OTHER_CHART));
        rig.order(report(&sent, status, filled));
        rig.unsent()
    };
    assert!(ends_away(OrderStatus::Filled, 2).is_empty());
    let warned = ends_away(OrderStatus::Cancelled, 1);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].starts_with("ONLY 1 OF 2 WAS FILLED"),
        "{warned:?}"
    );
}

#[test]
fn a_reverse_cut_short_after_it_closed_all_is_not_said_to_have_closed_a_part() {
    let mut rig = long(2);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(5)));
    rig.order(report(&sent, OrderStatus::Cancelled, 3));
    let warned = rig.unsent();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].starts_with("ONLY 3 OF 5 WAS FILLED"),
        "{warned:?}"
    );
}

#[test]
fn a_close_rejected_after_the_trader_acknowledged_it_is_said() {
    let mut rig = long(2);
    close(&mut rig, CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    rig.wait_out();
    rig.acknowledge();
    rig.order(report(&sent, OrderStatus::Rejected, 0));
    let warned = rig.unsent();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].starts_with("NOTHING WAS CLOSED"), "{warned:?}");
}

/// A frame tells the time, reads what came, and only then judges the time.
#[test]
fn a_line_read_in_the_frame_that_ends_the_wait_does_not_lose_the_waiting_close() {
    let mut rig = long(4);
    close(&mut rig, part(2));
    rig.after(WAIT_MS - 1);
    rig.say(PluginToHostMsg::Pong { seq: 0 });
    close(&mut rig, part(2));
    rig.now_ms += 1;
    rig.core.tell_time(rig.now_ms);
    let events = rig.say(PluginToHostMsg::Pong { seq: 0 });
    assert_eq!(closes(&rig), [-2, -2]);
    assert_eq!(exits_said(&events), [SECOND_CLOSE]);
}

#[test]
fn a_flatten_after_which_the_broker_still_shows_a_position_says_so() {
    for status in [OrderStatus::Rejected, OrderStatus::Cancelled] {
        let mut rig = long(2);
        flatten(&mut rig);
        let id = format!("flatten-{}", number(&rig));
        rig.order(closing(&id, OrderStatus::Working, 2, 0));
        rig.flattened(number(&rig));
        rig.order(closing(&id, status, 2, 0));
        rig.next_snapshot(2);
        let warned = rig.unsent().join(" ");
        assert!(warned.contains("still shows 2"), "{status:?}: {warned}");
        assert!(warned.starts_with(MAY_BE_OPEN));
    }
}

#[test]
fn a_close_that_ends_short_of_its_size_is_said_until_acknowledged() {
    for (status, filled, first) in [
        (OrderStatus::Rejected, 0, "NOTHING WAS CLOSED"),
        (OrderStatus::Expired, 1, "ONLY 1 OF 3 WAS FILLED"),
    ] {
        let mut rig = long(3);
        close(&mut rig, CloseAmount::All);
        let sent = rig.placed().pop().unwrap();
        rig.order(report(&sent, status, filled));
        rig.next_snapshot(3 - filled);
        let warned = rig.unsent();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].starts_with(first), "{warned:?}");
    }
}

#[test]
fn an_acknowledged_close_that_is_live_after_all_is_waited_for_again() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Unknown, 0));
    rig.acknowledge();
    rig.after(0);
    rig.order(report(&sent, OrderStatus::Working, 0));
    rig.next_snapshot_of(&[report(&sent, OrderStatus::Working, 0)], 3);
    assert_eq!(exits_said(&close(&mut rig, part(1))), [QUEUED]);
}

#[test]
fn an_acknowledged_flatten_ends_with_the_next_position_but_shortens_no_wait() {
    let mut rig = long(2);
    flatten(&mut rig);
    rig.reconnect(100, LOGIN);
    rig.snapshot(2);
    rig.acknowledge();
    rig.next_snapshot(2);
    assert_eq!(exits_said(&close(&mut rig, part(1))), [QUEUED]);
    let mut rig = long(2);
    flatten(&mut rig);
    rig.wait_out();
    rig.acknowledge();
    rig.next_snapshot(2);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(4)));
    assert_eq!(sent.quantity, dec(4), "a whole reverse again");
}

#[test]
fn a_reverse_and_a_flatten_on_an_inferred_position_say_what_may_be_wrong() {
    let infers = |net: i64| {
        let mut rig = long(net);
        rig.after(1_000);
        rig.core.ask();
        rig.after(0);
        rig.answer(&[], inferred(net), true);
        rig
    };
    let mut rig = infers(2);
    let events = rig.press(|core| core.submit(OrderIntent::market(Side::Sell, dec(4))));
    assert_eq!(exits_said(&events), [MAY_BE_CLOSED]);
    let mut rig = infers(0);
    assert_eq!(exits_said(&flatten(&mut rig)), [MAY_BE_CLOSED]);
    assert_eq!(rig.unsent(), [FLATTEN_BLIND]);
}

#[test]
fn a_waiting_exit_counts_as_a_close_on_its_way() {
    let mut rig = closed_unread(2);
    assert_eq!(rig.core.closes_in_flight(), 0);
    flatten(&mut rig);
    assert!(rig.core.exit_waits());
    assert_eq!((rig.core.closes_in_flight(), rig.core.in_flight()), (1, 1));
}

#[test]
fn a_close_of_nothing_is_not_sent() {
    let mut rig = long(2);
    assert_eq!(blocked(&close(&mut rig, part(0))), Some(CLOSE_NOT_SENT));
    assert!(rig.placed().is_empty() && !rig.core.exit_waits());
}

#[test]
fn a_silent_session_drops_what_waits_too() {
    let mut rig = long(2);
    close(&mut rig, part(1));
    rig.after(1_000);
    close(&mut rig, part(1));
    let events = rig.after(WAIT_MS);
    assert_eq!(dropped(&events), 1);
    assert_eq!(closes(&rig), [-1]);
}

#[test]
fn a_flatten_with_a_closing_order_still_unknown_is_not_finished() {
    let mut rig = long(3);
    flatten(&mut rig);
    let id = format!("flatten-{}", number(&rig));
    let unknown = closing(&format!("{id}-2"), OrderStatus::Unknown, 1, 0);
    rig.order(closing(&id, OrderStatus::Filled, 2, 2));
    rig.flatten_answer(
        number(&rig),
        true,
        std::slice::from_ref(&unknown),
        None,
        None,
    );
    rig.next_snapshot_of(&[unknown], 1);
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    assert_eq!(exits_said(&flatten(&mut rig)), [QUEUED]);
}

/// No position line or snapshot says yet what it left open.
#[test]
fn a_close_leaves_out_what_an_order_of_somebody_else_took() {
    let mut rig = long(3);
    let mut row = foreign("7", OrderStatus::Filled);
    row.filled = row.quantity;
    rig.order(row.clone());
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-1]);

    let mut rig = long(2);
    rig.order(row);
    let events = close(&mut rig, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_SETTLING));
    // The broker still shows all of it, so it is there to close.
    rig.next_snapshot(2);
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2]);
}

// --- beside an earlier close ----------------------------------------------

#[test]
fn a_close_leaves_out_what_an_earlier_one_may_still_take() {
    let mut rig = long(3);
    close(&mut rig, part(2));
    let first = rig.placed().pop().unwrap();
    rig.wait_out();
    assert_eq!(rig.in_doubt(), std::slice::from_ref(&first.id));
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2, -1]);
    rig.wait_out();
    let events = close(&mut rig, CloseAmount::All);
    assert_eq!(blocked(&events), Some(CLOSE_COVERED));
    assert_eq!(closes(&rig), [-2, -1]);
    // The first ended with nothing filled: that part can be closed again.
    rig.order(report(&first, OrderStatus::Rejected, 0));
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2, -1, -2]);
}

#[test]
fn a_close_covers_nothing_on_another_account_nor_once_it_was_checked() {
    let covered = || {
        let mut rig = long(2);
        close(&mut rig, CloseAmount::All);
        rig.wait_out();
        rig
    };
    let mut rig = covered();
    rig.say(account(LOGIN + 1));
    rig.after(1_000);
    rig.snapshot(2);
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2, -2]);
    assert_eq!(rig.placed()[1].account, account_name(LOGIN + 1));

    let mut rig = covered();
    rig.acknowledge();
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2, -2]);
}

/// An order of an earlier flatten, which the plugin leaves out of the next.
fn earlier(status: OrderStatus) -> OrderReport {
    closing("flatten-7", status, 2, 0)
}

#[test]
fn a_flatten_that_an_earlier_close_covers_says_when_to_press_again() {
    for status in [OrderStatus::Working, OrderStatus::Unknown] {
        let mut rig = long(2);
        flatten(&mut rig);
        rig.flatten_answer(number(&rig), false, &[earlier(status)], None, None);
        let text = rig.unsent().join(" ");
        assert!(text.starts_with(FLATTEN_COVERED), "{status:?}: {text}");
        assert!(text.contains("flatten-7"), "{status:?}: {text}");
        assert_eq!(rig.flattens().len(), 1, "nothing goes again by itself");
    }
    for part in ["12 s", "press Flatten again", "the broker's terminal"] {
        assert!(FLATTEN_COVERED.contains(part), "{part}");
    }
}

#[test]
fn a_flatten_stopped_for_another_reason_is_not_said_to_be_covered() {
    let mut rig = long(2);
    flatten(&mut rig);
    let ended = [earlier(OrderStatus::Cancelled)];
    rig.flatten_answer(number(&rig), false, &ended, None, Some("no position"));
    let mut other = long(2);
    flatten(&mut other);
    let working = [earlier(OrderStatus::Working)];
    let mismatch = Some(RefusalReason::AccountMismatch);
    other.flatten_answer(number(&other), false, &working, mismatch, None);
    for rig in [rig, other] {
        let text = rig.unsent().join(" ");
        assert!(text.starts_with(MAY_BE_OPEN), "{text}");
        assert!(!text.contains("12 s"), "{text}");
    }
}

/// The plugin closes the rest of a position 12 s after an earlier close, for a new
/// request only: nothing here may hold that one, or send it.
#[test]
fn a_flatten_pressed_12_s_after_a_covered_one_leaves_as_a_new_request() {
    let mut rig = long(2);
    flatten(&mut rig);
    let covering = [earlier(OrderStatus::Unknown)];
    rig.flatten_answer(number(&rig), false, &covering, None, None);
    for _ in 0..12 {
        rig.next_snapshot_of(&covering, 2);
    }
    assert_eq!(rig.flattens().len(), 1);
    flatten(&mut rig);
    let sent = rig.flattens();
    assert!(sent.len() == 2 && sent[1].0 > sent[0].0, "{sent:?}");
}

#[test]
fn an_answer_that_nothing_was_sent_is_said_also_after_the_flatten_was_acknowledged() {
    let mut rig = long(2);
    flatten(&mut rig);
    rig.wait_out();
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_doubts(shown), Ok(()));
    rig.next_snapshot(2);
    rig.flatten_answer(number(&rig), false, &[], None, Some("the market is closed"));
    let text = rig.unsent().join(" ");
    assert!(text.contains("the market is closed"), "{text}");
}

/// A market order against the position closes like a close, for as long as it may.
#[test]
fn a_close_leaves_out_a_market_order_that_got_no_end_however_long_ago() {
    for reported in [false, true] {
        let mut rig = long(2);
        let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
        if reported {
            rig.order(report(&sent, OrderStatus::Working, 0));
        }
        close(&mut rig, CloseAmount::All);
        assert!(rig.core.exit_waits());
        let events = rig.wait_out();
        assert_eq!(blocked_among(&events), [CLOSE_COVERED], "{reported}");
        assert!(closes(&rig).is_empty());
        rig.order(report(&sent, OrderStatus::Rejected, 0));
        close(&mut rig, CloseAmount::All);
        assert_eq!(closes(&rig), [-2]);
    }
}

/// The reasons among `events` for which something was not sent.
fn blocked_among(events: &[VenueEvent]) -> Vec<&'static str> {
    let reasons = events.iter().filter_map(|event| match event {
        VenueEvent::Rejected(RejectReason::Blocked(sentence)) => Some(*sentence),
        _ => None,
    });
    // That a position has no stop is news of it, not a reason.
    reasons.filter(|said| *said != NO_STOP_ORDER).collect()
}

/// The plugin closes what is open when it gets there, not what was when it was asked.
#[test]
fn a_flatten_that_got_no_end_covers_also_what_was_opened_after_it() {
    let mut rig = Rig::ready();
    let (_, bought) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    flatten(&mut rig);
    rig.order(report(&bought, OrderStatus::Filled, 2));
    assert_eq!(rig.core.closing(), dec(2));
    close(&mut rig, CloseAmount::All);
    let events = rig.wait_out();
    assert_eq!(blocked_among(&events), [CLOSE_COVERED]);
    assert!(closes(&rig).is_empty());
}

#[test]
fn a_flatten_that_is_over_covers_nothing_more() {
    let mut rig = long(3);
    flatten(&mut rig);
    let id = format!("flatten-{}", number(&rig));
    rig.order(closing(&id, OrderStatus::Cancelled, 3, 1));
    rig.flattened(number(&rig));
    rig.after(1_000);
    rig.answer(&[], inferred(2), true);
    rig.wait_out();
    close(&mut rig, CloseAmount::All);
    assert_eq!(closes(&rig), [-2]);
}

#[test]
fn a_snapshot_that_shows_an_exit_live_does_not_finish_it() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let sent = rig.placed().pop().unwrap();
    rig.wait_out();
    rig.acknowledge();
    rig.after(0);
    let working = report(&sent, OrderStatus::Working, 0);
    rig.next_snapshot_of(&[working], 3);
    let reverse = OrderIntent::market(Side::Sell, dec(4));
    let events = rig.press(|core| core.submit(reverse));
    assert!(blocked_among(&events).contains(&REVERSE_CUT), "{events:?}");
    assert_eq!(closes(&rig), [-1, -2], "never the whole reverse");
}

#[test]
fn an_exit_that_was_finished_and_shows_up_live_is_followed_again() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    let sent = rig.placed().pop().unwrap();
    rig.wait_out();
    rig.acknowledge();
    rig.next_snapshot(3);
    rig.order(report(&sent, OrderStatus::Working, 0));
    let events = close(&mut rig, part(1));
    assert_eq!(exits_said(&events), [SECOND_CLOSE]);

    let mut rig = long(3);
    flatten(&mut rig);
    rig.wait_out();
    rig.acknowledge();
    rig.next_snapshot(3);
    let id = format!("flatten-{}", number(&rig));
    rig.order(closing(&id, OrderStatus::Working, 3, 0));
    assert_eq!(exits_said(&flatten(&mut rig)), [SECOND_CLOSE]);
}

// --- how long a line stands -----------------------------------------------

#[test]
fn a_line_ends_when_the_next_exit_there_leaves() {
    let mut rig = long(2);
    close(&mut rig, CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Rejected, 0));
    rig.next_snapshot(2);
    assert_eq!(rig.unsent().len(), 1);
    close(&mut rig, CloseAmount::All);
    assert!(rig.unsent().is_empty());
}

#[test]
fn a_position_only_said_to_be_gone_ends_no_line() {
    let mut rig = long(2);
    close(&mut rig, CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Rejected, 0));
    rig.next_snapshot(0);
    rig.next_snapshot(0);
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.unsent().len(), 1, "no fill shows how it closed");
}

#[test]
fn a_line_of_a_chart_with_no_contract_can_be_acknowledged_there() {
    let mut rig = long(2);
    rig.press(|core| core.set_symbol("PETR4"));
    flatten(&mut rig);
    assert_eq!(rig.unsent(), [UNMAPPED_EXIT]);
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_reconcile(shown), Ok(()));
    assert!(rig.unsent().is_empty());
}

#[test]
fn a_line_from_before_the_account_was_named_ends_with_the_next_exit() {
    let mut rig = Rig::unconnected(config());
    rig.start_session();
    flatten(&mut rig);
    assert_eq!(rig.unsent(), [NO_ACCOUNT_TO_CLOSE]);
    rig.say(broker_link(true));
    rig.say(account(LOGIN));
    rig.snapshot(2);
    flatten(&mut rig);
    assert!(rig.unsent().is_empty(), "{:?}", rig.unsent());
}

#[test]
fn an_acknowledgement_of_an_older_list_ends_no_line() {
    let mut rig = long(2);
    let shown = rig.core.reconcile_report().revision;
    close(&mut rig, CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Rejected, 0));
    rig.next_snapshot(2);
    assert!(rig.core.ack_reconcile(shown).is_err());
    assert_eq!(rig.unsent().len(), 1);
}

/// Told to end, the plugin takes nothing more, so nothing may be in doubt for it.
#[test]
fn an_exit_pressed_while_the_session_ends_is_refused_and_goes_in_the_next() {
    let mut rig = long(2);
    rig.core.hold_exits(true);
    let events = close_by_hand(&mut rig, CloseAmount::All, &[]);
    assert_eq!(blocked(&events), Some(SESSION_ENDING));
    let events = flatten_by_hand(&mut rig, &[]);
    assert_eq!(blocked(&events), Some(SESSION_ENDING));
    assert_eq!(rig.unsent(), [SESSION_ENDING]);
    rig.reconnect(0, LOGIN);
    rig.core.hold_exits(false);
    rig.snapshot(2);
    assert!(rig.placed().is_empty() && rig.flattens().is_empty());
    assert!(rig.core.unclear_closes().is_empty() && rig.in_doubt().is_empty());
    flatten_by_hand(&mut rig, &[]);
    assert_eq!(rig.flattens().len(), 1);
    assert!(rig.unsent().is_empty(), "{:?}", rig.unsent());
}

/// A close and the closing half of a reverse, until they are answered.
#[test]
fn an_exit_without_an_answer_needs_its_session() {
    for reverse in [false, true] {
        let mut rig = long(2);
        assert!(!rig.core.needs_session());
        if reverse {
            rig.submit(OrderIntent::market(Side::Sell, dec(3)));
        } else {
            close(&mut rig, CloseAmount::All);
        }
        let sent = rig.placed().pop().unwrap();
        assert!(rig.core.needs_session(), "reverse {reverse}");
        rig.order(report(&sent, OrderStatus::Queued, 0));
        assert!(rig.core.needs_session(), "reverse {reverse}");
        rig.order(report(&sent, OrderStatus::Working, 0));
        assert!(!rig.core.needs_session(), "reverse {reverse}");
        flatten(&mut rig);
        assert!(rig.core.needs_session(), "reverse {reverse}: it waits");
    }
}

// --- by hand --------------------------------------------------------------

fn agent(name: &str) -> TradeOrigin {
    TradeOrigin::Agent(name.to_owned())
}

fn flatten_by_hand(rig: &mut Rig, beside: &[String]) -> Vec<VenueEvent> {
    rig.press(|core| core.flatten_by_hand(&TradeOrigin::Trader, beside))
}

fn close_by_hand(rig: &mut Rig, amount: CloseAmount, beside: &[String]) -> Vec<VenueEvent> {
    rig.press(|core| core.close_by_hand(&TradeOrigin::Trader, amount, beside, "asked"))
}

/// `covered` of `net` were closed 6 s ago, and nobody answered.
fn unclear(net: i64, covered: i64) -> (Rig, Vec<String>) {
    let mut rig = long(net);
    close(&mut rig, part(covered));
    rig.wait_out();
    let unclear = rig.core.unclear_closes();
    assert_eq!(unclear.len(), 1);
    (rig, unclear)
}

#[test]
fn a_flatten_by_hand_beside_a_close_in_doubt_closes_only_the_rest() {
    let (mut rig, _) = unclear(3, 1);
    let events = flatten_by_hand(&mut rig, &[]);
    let beside = VenueNotice::ClosedBeside {
        closing: dec(2),
        covered: dec(1),
    };
    assert!(events.contains(&VenueEvent::Notice(beside)), "{events:?}");
    assert_eq!((closes(&rig), rig.flattens().len()), (vec![-1, -2], 0));
}

#[test]
fn a_flatten_by_hand_cancels_what_rests_with_the_rest_it_closes() {
    let mut rig = long(3);
    let (_, resting) = rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(100)));
    rig.order(report(&resting, OrderStatus::Working, 0));
    close(&mut rig, part(1));
    rig.wait_out();
    flatten_by_hand(&mut rig, &[]);
    let cancelled = rig.log.iter().any(
        |(_, message)| matches!(message, HostToPluginMsg::OrderCancel { id, .. } if *id == resting.id),
    );
    assert!(cancelled);
    assert_eq!(closes(&rig), [-1, -2]);
}

#[test]
fn a_flatten_by_hand_that_a_close_in_doubt_covers_is_asked_for_twice() {
    let (mut rig, beside) = unclear(2, 2);
    assert_eq!(
        blocked(&flatten_by_hand(&mut rig, &[])),
        Some(UNCLEAR_CLOSE)
    );
    assert_eq!((closes(&rig).len(), rig.flattens().len()), (1, 0));
    flatten_by_hand(&mut rig, &beside);
    assert_eq!((closes(&rig).len(), rig.flattens().len()), (1, 1));
}

#[test]
fn a_close_by_hand_beside_a_close_in_doubt_is_asked_for_twice() {
    let (mut rig, beside) = unclear(2, 2);
    let events = close_by_hand(&mut rig, CloseAmount::All, &[]);
    assert_eq!(blocked(&events), Some("asked"));
    assert_eq!(closes(&rig), [-2]);
    close_by_hand(&mut rig, part(1), &beside);
    assert_eq!(closes(&rig), [-2, -1]);
}

#[test]
fn a_close_by_hand_that_would_not_go_anyway_says_why_and_asks_nothing() {
    let (mut rig, _) = unclear(2, 2);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    let events = close_by_hand(&mut rig, CloseAmount::All, &[]);
    assert_eq!(blocked(&events), Some(CLOSE_UNKNOWN));
}

/// Pressed beside one close only, another one that got no answer was not shown to him.
#[test]
fn a_press_beside_one_close_does_not_answer_for_another() {
    let (mut rig, beside) = unclear(3, 1);
    close(&mut rig, part(1));
    rig.wait_out();
    assert_eq!(rig.core.unclear_closes().len(), 2);
    let events = close_by_hand(&mut rig, CloseAmount::All, &beside);
    assert_eq!(blocked(&events), Some("asked"));
    assert_eq!(closes(&rig), [-1, -1]);
}

/// A close in doubt, one after it that is not over, and an exit of the trader's hand
/// that waits.
fn one_waits(hand: &TradeOrigin) -> Rig {
    let mut rig = long(4);
    close(&mut rig, part(1));
    rig.wait_out();
    let sent = rig.placed().pop().unwrap();
    rig.order(report(&sent, OrderStatus::Working, 0));
    close(&mut rig, part(1));
    rig.press(|core| core.close_by_hand(hand, part(1), &[], "asked"));
    assert!(rig.core.exit_waits());
    rig.order(report(&sent, OrderStatus::Unknown, 0));
    assert_eq!(rig.core.unclear_closes(), [sent.id]);
    rig
}

#[test]
fn a_press_by_hand_takes_its_own_waiting_exit_back_and_nobody_elses() {
    let mut rig = one_waits(&TradeOrigin::Trader);
    let events = close_by_hand(&mut rig, part(1), &[]);
    assert_eq!(dropped(&events), 1);
    assert!(!rig.core.exit_waits());

    let mut rig = one_waits(&agent("one"));
    let events = close_by_hand(&mut rig, part(1), &[]);
    assert_eq!(dropped(&events), 0);
    assert!(rig.core.exit_waits());
}

/// The trading lock and the kill switch have nobody to ask.
#[test]
fn a_flatten_nobody_pressed_by_hand_goes_beside_a_close_in_doubt() {
    let mut rig = long(3);
    close(&mut rig, part(1));
    rig.wait_out();
    flatten(&mut rig);
    rig.press(|core| core.halt());
    assert_eq!(rig.flattens().len(), 2);
}

/// A flatten in doubt covers all that is open, until a hand answered for it.
#[test]
fn a_close_by_hand_beside_a_flatten_in_doubt_goes_when_pressed_again() {
    let mut rig = long(2);
    flatten(&mut rig);
    rig.wait_out();
    let beside = rig.core.unclear_closes();
    assert_eq!(beside.len(), 1);
    let events = close_by_hand(&mut rig, CloseAmount::All, &[]);
    assert_eq!(blocked(&events), Some("asked"));
    close_by_hand(&mut rig, CloseAmount::All, &beside);
    assert_eq!(closes(&rig), [-2]);
}

#[test]
fn an_exit_that_took_the_place_of_another_hands_is_taken_back_by_neither() {
    let mut rig = one_waits(&TradeOrigin::Trader);
    let first = rig.placed()[0].clone();
    rig.order(report(&first, OrderStatus::Working, 0));
    rig.press(|core| core.flatten_by_hand(&agent("one"), &[]));
    rig.order(report(&first, OrderStatus::Unknown, 0));
    let events = rig.press(|core| core.close_by_hand(&agent("one"), part(1), &[], "asked"));
    assert_eq!(dropped(&events), 0);
    assert!(rig.core.exit_waits());
}

/// A session told to end takes nothing more, so a cancel would be lost in silence.
#[test]
fn a_cancel_pressed_while_the_session_ends_says_nothing_was_sent() {
    let mut rig = long(2);
    let (id, _) = rig.submit(OrderIntent::limit(Side::Buy, 1.into(), dec(PRICE - 50)));
    rig.core.hold_exits(true);
    let events = rig.press(|core| core.cancel(id));
    assert_eq!(blocked(&events), Some(CANCEL_NOT_SENT));
    assert!(rig.cancels().is_empty());
    rig.core.hold_exits(false);
    rig.press(|core| core.cancel(id));
    assert_eq!(rig.cancels().len(), 1);
}
