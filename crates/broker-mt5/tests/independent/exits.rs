//! An independent try at making a position end larger, reversed or left open
//! without the trader being told: exits pressed while orders, answers and the
//! link misbehave.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::{
    BrokerVenue, RejectReason, TradingVenue, VenueEvent, VenueNotice, VenueRequest,
};

use super::desk::{Desk, Exit};
use super::exchange::{Answer, Exchange, SYMBOL};

fn all_flat(cases: Vec<(String, Result<(), String>)>) {
    let wrong: Vec<String> = (cases.into_iter())
        .filter_map(|(case, end)| end.err().map(|why| format!("{case}: {why}")))
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// --- the answer that says nothing -----------------------------

/// An order answered with a timeout, then the exit, then the order goes out.
#[test]
fn a_timed_out_order_that_goes_out_after_the_exit_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (1, 1), (3, -1), (0, 1)] {
        for exit in [Exit::Close, Exit::Flatten] {
            if start == 0 && matches!(exit, Exit::Close) {
                continue;
            }
            let mut desk = Desk::new(start);
            desk.exchange
                .answers
                .push_back(Answer::Timeout(Some(1_500)));
            desk.order(order);
            desk.pump(100);
            desk.exit(exit);
            desk.settle();
            cases.push((format!("{start}, {order}, {exit:?}"), desk.flat()));
        }
    }
    all_flat(cases);
}

/// A close answered with a timeout reads as refused, so it is pressed again.
#[test]
fn a_timed_out_close_pressed_again_ends_flat() {
    let mut cases = Vec::new();
    for exit in [Exit::Close, Exit::Flatten] {
        let mut desk = Desk::new(1);
        desk.exchange
            .answers
            .push_back(Answer::Timeout(Some(1_500)));
        desk.exit(exit);
        desk.pump(100);
        desk.exit(exit);
        desk.settle();
        cases.push((format!("{exit:?}"), desk.flat()));
    }
    all_flat(cases);
}

/// The last close of a waiting exit times out and is pressed again.
#[test]
fn a_timed_out_last_close_pressed_again_ends_flat() {
    let mut desk = Desk::new(0);
    desk.order(1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.fill_all();
    desk.exchange
        .answers
        .push_back(Answer::Timeout(Some(1_500)));
    desk.pump(100);
    desk.pump(100);
    let unclear = |event: &VenueEvent| {
        matches!(
            event,
            VenueEvent::Rejected(RejectReason::Unclear {
                request: VenueRequest::Close,
                ..
            })
        )
    };
    assert!(desk.said.iter().any(unclear), "it is said: {:?}", desk.said);
    assert!(!desk.close_refused(), "nobody refused it: {:?}", desk.said);
    desk.exit(Exit::Flatten);
    desk.settle();
    all_flat(vec![("flatten again".to_owned(), desk.flat())]);
}

/// The part closed at once times out; the exit pressed again during the wait
/// must not send that part a second time.
#[test]
fn a_timed_out_first_part_is_not_sent_twice() {
    let mut desk = Desk::new(3);
    desk.order(-1);
    desk.pump(100);
    desk.exchange
        .answers
        .push_back(Answer::Timeout(Some(1_500)));
    desk.exit(Exit::Flatten);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.accept();
    let closes = (desk.exchange.log.iter())
        .filter(|line| line.starts_with("close"))
        .count();
    let log = desk.log();
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
    assert_eq!(
        closes, 1,
        "sent again while the first may still go out: {log}"
    );
}

/// The answer comes during the wait: this is what the wait is for.
#[test]
fn a_timeout_during_the_wait_ends_flat_whether_the_order_goes_out_or_not() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (1, 1), (3, -1), (0, 1)] {
        for goes_out in [None, Some(1_500), Some(4_500)] {
            let mut desk = Desk::new(start);
            desk.exchange.answers.push_back(Answer::Timeout(goes_out));
            desk.order(order);
            desk.exit(Exit::Flatten);
            desk.settle();
            cases.push((format!("{start}, {order}, {goes_out:?}"), desk.flat()));
        }
    }
    all_flat(cases);
}

// --- fills in parts, stops, refusals -----------------------------------------

#[test]
fn parts_filled_between_presses_are_never_closed_twice() {
    let mut desk = Desk::new(5);
    desk.order(-3);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    desk.exchange.fill(0, 1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    let close = (desk.exchange.queue.iter()).position(|order| order.close);
    desk.exchange.fill(close.unwrap(), 1);
    desk.pump(100);
    desk.exit(Exit::Close);
    // The exchange drops what is left of his order.
    let sell = (desk.exchange.queue.iter()).position(|order| !order.close);
    desk.exchange.drop_rest(sell.unwrap());
    desk.settle();
    assert_eq!(desk.flat(), Ok(()));
}

/// The stop takes the position while the exit waits.
#[test]
fn a_stop_filled_during_the_wait_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(2, -1), (1, -1), (1, -2), (1, 1)] {
        for close_reached in [false, true] {
            let mut desk = Desk::new(start);
            desk.order(order);
            desk.pump(100);
            desk.exit(Exit::Flatten);
            if close_reached {
                desk.exchange.accept();
            }
            desk.exchange.stop();
            desk.settle();
            let case = format!("{start}, {order}, close at the exchange {close_reached}");
            cases.push((case, desk.flat()));
        }
    }
    all_flat(cases);
}

/// The last close is refused, or dropped half filled: said, still shown, and
/// one more press finishes it.
#[test]
fn a_last_close_that_fails_is_said_and_can_be_pressed_again() {
    for refused in [true, false] {
        let mut desk = Desk::new(0);
        desk.order(3);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.fill_all();
        if refused {
            desk.exchange.answers.push_back(Answer::Refuse);
        }
        desk.said.clear();
        desk.pump(100);
        desk.pump(100);
        if !refused {
            desk.exchange.fill(0, 1);
            desk.exchange.drop_rest(0);
        }
        desk.pump(100);
        desk.pump(100);
        assert!(desk.close_refused(), "{refused}: {:?}", desk.said);
        assert_eq!(desk.shown(), if refused { 3 } else { 2 });
        assert!(!desk.venue.exit_waits());
        desk.exit(Exit::Flatten);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{refused}");
    }
}

/// His order is refused outright while the exit waits.
#[test]
fn a_refused_order_leaves_the_whole_position_to_the_exit() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (3, -1), (2, 1)] {
        let mut desk = Desk::new(start);
        desk.exchange.answers.push_back(Answer::Refuse);
        desk.order(order);
        desk.exit(Exit::Close);
        desk.settle();
        cases.push((format!("{start}, {order}"), desk.flat()));
    }
    all_flat(cases);
}

// --- limit orders ------------------------------------------------------------

/// A limit that fills as it arrives, then Flatten before its answer.
#[test]
fn an_unanswered_limit_filled_before_its_cancel_ends_flat() {
    let mut cases = Vec::new();
    for (start, limit) in [(0, 1), (1, 1), (1, -1), (2, -1)] {
        let mut desk = Desk::new(start);
        desk.limit(limit);
        desk.exit(Exit::Flatten);
        desk.exchange.accept_at_most(1);
        desk.exchange.fill_all();
        desk.settle();
        cases.push((format!("{start}, limit {limit}"), desk.flat()));
    }
    all_flat(cases);
}

/// A resting limit that fills just before its cancel arrives.
#[test]
fn a_resting_limit_filled_before_its_cancel_ends_flat() {
    let mut cases = Vec::new();
    for (start, limit) in [(0, 1), (1, 1), (1, -1), (2, -1)] {
        let mut desk = Desk::new(start);
        desk.limit(limit);
        desk.pump(100);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.fill_all();
        desk.settle();
        cases.push((format!("{start}, limit {limit}"), desk.flat()));
    }
    all_flat(cases);
}

// --- leaving during the wait --------------------------------------------------

/// Logged out with the order never answered, then with the link lost too.
#[test]
fn a_log_out_during_the_wait_ends_flat_and_calls_nothing_unknown() {
    for link_lost in [false, true] {
        let mut desk = Desk::new(1);
        desk.order(-2);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.exchange.logged_out = true;
        for _ in 0..3 {
            desk.pump(1_000);
        }
        if link_lost {
            desk.drop_link(true, false, true);
        }
        assert!(desk.venue.exit_waits(), "{link_lost}");
        assert!(!desk.said_unknown(), "{link_lost}: {:?}", desk.said);
        desk.exchange.logged_out = false;
        desk.pump(100);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{link_lost}");
        assert!(!desk.said_unknown(), "{link_lost}: {:?}", desk.said);
    }
}

/// Away to another asset and back while the order still rests: the exit was
/// given up aloud, and a new press works.
#[test]
fn an_asset_change_and_back_says_the_exit_is_gone_and_a_new_press_ends_flat() {
    for filled_while_away in [false, true] {
        let mut desk = Desk::new(1);
        desk.order(-2);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.said.clear();
        for symbol in ["WDOF27", SYMBOL] {
            let events = BrokerVenue::set_symbol(&mut desk.venue, symbol);
            desk.said.extend(events);
            desk.pump(100);
            if filled_while_away {
                desk.exchange.fill_all();
            }
        }
        let dropped = VenueEvent::Notice(VenueNotice::ExitDropped);
        assert!(desk.said.contains(&dropped), "{:?}", desk.said);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{filled_while_away}");
    }
}

/// The kill switch takes the exit over; cleared before the bridge swept, the
/// exit is neither finished nor said to be gone.
#[test]
fn a_kill_switch_cleared_at_once_during_the_wait_does_not_lose_the_exit() {
    let mut desk = Desk::new(1);
    desk.order(1);
    desk.pump(100);
    desk.exit(Exit::Flatten);
    let halted = desk.venue.halt();
    desk.said.extend(halted);
    let resumed = desk.venue.resume();
    desk.said.extend(resumed);
    desk.settle();
    assert!(!desk.venue.halted());
    let told = (desk.said).contains(&VenueEvent::Notice(VenueNotice::ExitDropped));
    assert!(desk.flat().is_ok() || told, "{:?}", desk.flat());
}

// --- every answer that does not say whether it went out ------------------------

fn unsure_answers(goes_out: Option<i64>) -> [Answer; 3] {
    [
        Answer::Timeout(goes_out),
        Answer::ServerLost(goes_out),
        Answer::Nothing(goes_out),
    ]
}

/// The order, the close or both are answered that way; the exit is pressed
/// before or after the answer is read.
#[test]
fn an_answer_that_says_nothing_never_leaves_a_position() {
    let mut cases = Vec::new();
    for goes_out in [None, Some(200), Some(1_500), Some(4_000), Some(5_500)] {
        for answer in unsure_answers(goes_out)
            .into_iter()
            .chain([Answer::NoTicket])
        {
            for (start, order) in [(1, -1), (1, -2), (1, 1), (3, -1), (0, 1), (-2, 1)] {
                for (which, read) in [(0, true), (0, false), (1, true), (2, true), (2, false)] {
                    let mut desk = Desk::new(start);
                    // 0: the order; 1: the close; 2: both.
                    if which == 1 {
                        desk.exchange.answers.push_back(Answer::Accept);
                    }
                    desk.exchange.answers.push_back(answer);
                    if which == 2 {
                        desk.exchange.answers.push_back(answer);
                    }
                    desk.order(order);
                    if read {
                        desk.pump(100);
                    }
                    let mut end = Ok(());
                    for _ in 0..3 {
                        desk.said.clear();
                        desk.exit(Exit::Flatten);
                        desk.settle();
                        end = desk.flat();
                        // Said and still open: he presses again.
                        if end.is_ok() || !desk.exit_said() {
                            break;
                        }
                    }
                    let case = format!("{start}, {order}, {answer:?}, which {which}, read {read}");
                    cases.push((case, end));
                }
            }
        }
    }
    all_flat(cases);
}

/// Whatever is never answered or never goes out, the wait has an end.
#[test]
fn no_wait_is_longer_than_ten_seconds() {
    let mut wrong = Vec::new();
    let mut answers = unsure_answers(None).to_vec();
    answers.extend([Answer::Refuse, Answer::NoTicket, Answer::Accept]);
    for answer in answers {
        for reached in [true, false] {
            let mut desk = Desk::new(1);
            desk.exchange.answers.push_back(answer);
            desk.order(-1);
            if reached {
                desk.pump(100);
            } else {
                // Lost on the way: the bridge lives and never answers.
                let _lost = desk.exchange.bridge.take_sent();
                desk.exchange.answers.clear();
            }
            desk.exit(Exit::Flatten);
            let pressed = desk.now;
            while desk.venue.exit_waits() && desk.now - pressed < 30_000 {
                desk.pump(100);
                desk.exchange.fill_all();
            }
            let waited = desk.now - pressed;
            desk.settle();
            if waited > 10_000 || desk.flat().is_err() {
                let end = desk.flat();
                wrong.push(format!("{answer:?}, {reached}: {waited} ms, {end:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// --- the bridge restarts during a close, then a new order ----------------------

/// When the old close fills, against the new order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Old {
    BeforeOrder,
    AfterOrder,
    /// In the middle of the read after the order was sent.
    Torn,
    AfterExit,
    Never,
}

#[test]
fn a_bridge_restart_during_a_close_then_a_new_order_ends_flat() {
    let mut cases = Vec::new();
    for same in [false, true] {
        for old in [
            Old::BeforeOrder,
            Old::AfterOrder,
            Old::Torn,
            Old::AfterExit,
            Old::Never,
        ] {
            for (start, order) in [(-1, 1), (1, -1), (2, -1), (-1, 2), (1, 1), (-2, -1)] {
                for waited in [0, 1, 7] {
                    for both in [false, true] {
                        let mut desk = Desk::new(start);
                        desk.exit(Exit::Close);
                        desk.drop_link(old != Old::Never, false, same);
                        for _ in 0..waited {
                            desk.pump(1_000);
                        }
                        if old == Old::BeforeOrder {
                            desk.exchange.fill_all();
                        }
                        desk.order(order);
                        match old {
                            Old::AfterOrder => desk.exchange.fill_all(),
                            Old::Torn if !desk.exchange.queue.is_empty() => {
                                desk.torn(|exchange| exchange.torn_state(0, 9, false));
                            }
                            _ => {}
                        }
                        if both {
                            desk.exit(Exit::Close);
                        }
                        desk.said.clear();
                        desk.exit(Exit::Flatten);
                        desk.settle();
                        let case = format!(
                            "same {same}, {old:?}, {start}, {order}, after {waited} s, close too {both}"
                        );
                        cases.push((case, desk.flat()));
                    }
                }
            }
        }
    }
    all_flat(cases);
}

// --- reads torn, orders vanished, the kill switch ------------------------------

/// A stop or his order fills in the middle of the read the exit is sized on.
#[test]
fn an_exit_on_a_torn_read_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(1, -1), (1, -2), (2, -1), (0, 1), (1, 1), (-1, 3)] {
        for exits in [
            vec![Exit::Flatten],
            vec![Exit::Close, Exit::Flatten],
            vec![Exit::Flatten, Exit::Close],
        ] {
            for before in [false, true] {
                for stop in [false, true] {
                    let mut desk = Desk::new(start);
                    desk.order(order);
                    desk.pump(100);
                    if stop {
                        desk.torn(Exchange::torn_stop);
                    } else {
                        desk.torn(|exchange| exchange.torn_state(0, 9, before));
                    }
                    for exit in &exits {
                        desk.exit(*exit);
                    }
                    desk.settle();
                    let case = format!("{start}, {order}, {exits:?}, {before}, stop {stop}");
                    cases.push((case, desk.flat()));
                }
            }
        }
    }
    all_flat(cases);
}

/// A limit left the list, filled or half filled, and its deal comes late.
#[test]
fn a_limit_whose_deal_comes_late_ends_flat() {
    let mut cases = Vec::new();
    for (start, limit) in [(0, 2), (1, 2), (1, -2), (3, -2)] {
        for part in [1, 2] {
            for late in [1, 3, 8] {
                let mut desk = Desk::new(start);
                desk.limit(limit);
                desk.pump(100);
                desk.pump(100);
                desk.exchange.withhold = true;
                desk.exchange.fill(0, part);
                desk.exit(Exit::Flatten);
                for _ in 0..late {
                    desk.pump(1_000);
                }
                desk.exchange.withhold = false;
                desk.settle();
                let case = format!("{start}, limit {limit}, filled {part}, {late} s late");
                cases.push((case, desk.flat()));
            }
        }
    }
    all_flat(cases);
}

/// The kill switch, with the bridge's own sweep, comes and goes in the wait.
#[test]
fn a_kill_switch_during_the_wait_ends_flat() {
    let mut cases = Vec::new();
    for (start, order) in [(1, 1), (1, -1), (1, -2), (3, -1), (0, 2)] {
        for held in [Some(0), Some(1), Some(12), Some(40), None] {
            for again in [false, true] {
                let mut desk = Desk::new(start);
                desk.order(order);
                desk.pump(100);
                desk.exit(Exit::Flatten);
                let events = desk.venue.halt();
                desk.said.extend(events);
                for _ in 0..held.unwrap_or(5) {
                    desk.pump(100);
                }
                if again {
                    desk.exit(Exit::Flatten);
                }
                if held.is_some() {
                    let events = desk.venue.resume();
                    desk.said.extend(events);
                }
                desk.settle();
                let case = format!("{start}, {order}, held {held:?}, pressed again {again}");
                cases.push((case, desk.flat()));
            }
        }
    }
    all_flat(cases);
}

/// Two of his orders fill in one read, one before and one after the position
/// was read, and their sizes cancel out: the venue shows no position and the
/// broker has one. Flatten closes it or says something.
#[test]
fn a_flatten_after_two_fills_that_cancel_out_in_one_read_is_not_silent() {
    let mut desk = Desk::new(-1);
    desk.order(-1);
    desk.order(1);
    desk.pump(100);
    desk.torn(|exchange| {
        exchange.fill(1, 1);
        exchange.torn_state(0, 1, false);
    });
    assert_eq!((desk.exchange.net, desk.shown()), (-1, 0));
    desk.said.clear();
    desk.exit(Exit::Flatten);
    let said = !desk.said.is_empty();
    desk.settle();
    assert!(said || desk.flat().is_ok(), "{:?}", desk.flat());
}

/// The kill switch beside an order on its way, listed or in doubt, with the
/// link dropping: it ends flat, and cleared, the account trades again.
#[test]
fn a_kill_switch_ends_flat_beside_an_order_on_its_way_across_a_dropped_link() {
    let mut wrong = Vec::new();
    for beside in ["limit", "listed", "lost", "late"] {
        for (flatten_first, same_bridge) in
            [(false, true), (false, false), (true, true), (true, false)]
        {
            let mut desk = Desk::commented(2);
            match beside {
                "limit" => desk.limit(1),
                "listed" => desk.order(-4),
                _ => {
                    let late = (beside == "late").then_some(20_000);
                    desk.exchange.answers.push_back(Answer::Timeout(late));
                    desk.order(-4);
                }
            }
            desk.pump(100);
            if flatten_first {
                desk.exit(Exit::Flatten);
            }
            let events = desk.venue.halt();
            desk.said.extend(events);
            desk.drop_link(true, false, same_bridge);
            for _ in 0..3 {
                desk.settle();
            }
            let case = format!("{beside}, flatten {flatten_first}, same {same_bridge}");
            let (net, shown) = (desk.exchange.net, desk.shown());
            if (net, shown) != (0, 0) || desk.forgotten_orders() > 0 {
                wrong.push(format!(
                    "{case}: holds {net}, shown {shown}: {}",
                    desk.log()
                ));
                continue;
            }
            let events = desk.venue.resume();
            desk.said.extend(events);
            desk.settle();
            if desk.doubts() > 0 && desk.ack().is_err() {
                wrong.push(format!("{case}: no acknowledgement"));
                continue;
            }
            desk.order(1);
            desk.settle();
            if (desk.exchange.net, desk.shown()) != (1, 1) {
                let why = desk.venue.entry_block();
                wrong.push(format!(
                    "{case}: cleared, no entry: {why:?}, {}",
                    desk.log()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
