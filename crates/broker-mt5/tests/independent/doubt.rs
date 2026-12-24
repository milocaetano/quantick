//! Orders the terminal did not clearly answer: what is refused, what stays
//! free, what ends the doubt, and one that turns up after all.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::{BrokerVenue, TradingVenue};

use super::desk::{Desk, Exit};
use super::exchange::{Answer, Comments};
use super::random::log;

const KEPT: [Comments; 8] = [
    Comments::Kept,
    Comments::Dropped,
    Comments::Cut(31),
    Comments::Cut(20),
    Comments::Cut(16),
    Comments::Cut(8),
    Comments::Other,
    Comments::NoField,
];

fn none_wrong(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Flatten until flat, three presses at most; an answer may be unclear again.
fn flat_in_three(desk: &mut Desk) -> Result<(), String> {
    for _ in 0..3 {
        desk.exit(Exit::Flatten);
        desk.settle();
    }
    desk.flat()
}

/// Whether an entry is taken now. One that is stays at the exchange.
fn enters(desk: &mut Desk) -> bool {
    let before = desk.exchange.log.len();
    desk.order(1);
    desk.pump(100);
    desk.exchange.log[before..]
        .iter()
        .any(|line| line.starts_with("submit"))
}

/// Closes answered without a clear word, over and over, the trader pressing
/// twice a second: how long nothing goes out.
#[test]
fn repeated_unclear_answers_never_hold_a_press_longer_than_the_wait() {
    let mut wrong = Vec::new();
    for code in [10011, 10012, 10023, 10028, 10031, 19_999] {
        for (start, order) in [(2, 0), (3, -1), (1, 1)] {
            let mut desk = Desk::new(start);
            if order != 0 {
                desk.order(order);
            }
            let (mut last, mut longest, mut sent) = (desk.now, 0, 0);
            for tick in 0..600 {
                while desk.exchange.answers.len() < 3 {
                    desk.exchange.answers.push_back(Answer::Code(code, None));
                }
                if tick % 5 == 0 {
                    desk.exit(Exit::Flatten);
                }
                desk.pump(100);
                let closes = desk.exchange.log.iter().filter(|l| l.starts_with("close"));
                let closes = closes.count();
                if closes > sent {
                    longest = longest.max(desk.now - last);
                    (last, sent) = (desk.now, closes);
                }
            }
            longest = longest.max(desk.now - last);
            log(&format!(
                "UNCLEAR {code} from {start}, order {order}: {sent} closes in 60 s, longest without one {longest} ms"
            ));
            if longest > 6_600 {
                wrong.push(format!("{code}, {start}, {order}: {longest} ms"));
            }
            desk.exchange.answers.clear();
            let end = flat_in_three(&mut desk);
            wrong.extend(end.err().map(|why| format!("{code}, {start}: {why}")));
        }
    }
    none_wrong(&wrong);
}

/// One press: the order's answer comes after five and a half seconds and is
/// unclear, so its own six seconds start only then.
#[test]
fn one_press_beside_a_slow_unclear_answer_is_only_looked_at() {
    let mut desk = Desk::new(1);
    desk.order(-1);
    desk.exit(Exit::Flatten);
    let pressed = desk.now;
    for _ in 0..55 {
        desk.now += 100;
        desk.exchange.now = desk.now;
        desk.exchange.state();
        desk.poll();
    }
    desk.exchange.answers.push_back(Answer::Code(10011, None));
    while desk.venue.exit_waits() && desk.now - pressed < 60_000 {
        desk.pump(100);
    }
    let waited = desk.now - pressed;
    log(&format!(
        "SLOW AND UNCLEAR: the press waited {waited} ms, {}",
        desk.log()
    ));
    desk.settle();
    if desk.flat().is_err() && desk.exit_said() {
        // Dropped at the end of its life, aloud: one more press.
        desk.exit(Exit::Flatten);
        desk.settle();
    }
    assert_eq!(desk.flat(), Ok(()));
    assert!(waited <= 13_000, "{waited} ms");
}

/// Until something shows the order, no entry goes out, whatever the code and
/// however long it takes; exits always do.
#[test]
fn while_in_doubt_entries_wait_and_exits_go() {
    let mut wrong = Vec::new();
    for code in [10011, 10012, 10023, 10028, 10031, 19_999] {
        for comments in KEPT {
            let case = format!("{code}, {comments:?}");
            let mut desk = Desk::new(1);
            desk.exchange.comments = comments;
            desk.exchange.answers.push_back(Answer::Code(code, None));
            desk.order(1);
            desk.pump(100);
            if desk.doubts() != 1 || !desk.said_unknown() {
                wrong.push(format!("{case}: {} doubts, {:?}", desk.doubts(), desk.said));
            }
            for seconds in [0, 10, 100] {
                for _ in 0..seconds {
                    desk.pump(1_000);
                }
                if enters(&mut desk) {
                    wrong.push(format!("{case}: an entry went out after {seconds} s"));
                }
            }
            let end = flat_in_three(&mut desk);
            wrong.extend(end.err().map(|why| format!("{case}: {why}")));
            if desk.ack().is_err() || !enters(&mut desk) {
                wrong.push(format!("{case}: no entry after the acknowledgement"));
            }
        }
    }
    none_wrong(&wrong);
}

/// The order was live: the doubt ends by itself where its comment came
/// through, and by the trader's word where not. What is shown is what is held.
#[test]
fn an_order_that_was_live_is_found_and_counted_whole() {
    let mut wrong = Vec::new();
    let mut by_hand = Vec::new();
    let answers = [
        Answer::Out(10012, true),
        Answer::Out(10012, false),
        Answer::Code(10011, Some(200)),
        Answer::Code(10012, Some(4_000)),
        Answer::Code(10031, Some(30_000)),
    ];
    for answer in answers {
        for comments in KEPT {
            for (start, order) in [(0, 3), (1, 3), (3, -2), (1, -3)] {
                for parts in [3, 1] {
                    for restart in [false, true] {
                        let case = format!(
                            "{answer:?}, {comments:?}, {start}, {order}, parts of {parts}, restart {restart}"
                        );
                        let mut desk = Desk::new(start);
                        desk.exchange.comments = comments;
                        desk.exchange.answers.push_back(answer);
                        desk.order(order);
                        desk.pump(100);
                        for second in 0..40 {
                            desk.pump(1_000);
                            if !desk.exchange.queue.is_empty() {
                                desk.exchange.fill(0, parts);
                            }
                            if restart && second == 1 {
                                desk.drop_link(false, false, false);
                            }
                        }
                        desk.pump(100);
                        desk.pump(100);
                        let (net, shown) = (desk.exchange.net, desk.shown());
                        if net != start + order || shown != net {
                            wrong.push(format!("{case}: {net} at the broker, {shown} shown"));
                        }
                        if desk.doubts() > 0 {
                            by_hand.push(case.clone());
                            if let Err(why) = desk.ack() {
                                wrong.push(format!("{case}: no acknowledgement: {why}"));
                            }
                        }
                        if !enters(&mut desk) {
                            wrong.push(format!("{case}: stuck, {:?}", desk.venue.entry_block()));
                        }
                        let end = flat_in_three(&mut desk);
                        wrong.extend(end.err().map(|why| format!("{case}: {why}")));
                    }
                }
            }
        }
    }
    let kept: Vec<_> = (by_hand.iter())
        .filter(|case| case.contains("Kept"))
        .collect();
    log(&format!(
        "BY HAND: {} of 320, with the comment kept {kept:?}",
        by_hand.len()
    ));
    wrong.extend(
        kept.iter()
            .map(|case| format!("{case}: not found by its comment")),
    );
    none_wrong(&wrong);
}

/// The deal is read before the answer: the bridge answers late.
#[test]
fn a_deal_before_the_unclear_answer_leaves_nobody_stuck() {
    let mut wrong = Vec::new();
    for answer in [Answer::Out(10012, true), Answer::Out(10011, false)] {
        for comments in KEPT {
            for (start, order, most) in [(0, 2, 2), (0, 2, 1), (1, -1, 1), (1, -2, 2)] {
                for held in [1, 3, 9] {
                    let case =
                        format!("{answer:?}, {comments:?}, {start}, {order}, {most}, {held} s");
                    let mut desk = Desk::new(start);
                    desk.exchange.comments = comments;
                    desk.exchange.answers.push_back(answer);
                    desk.exchange.hold_replies = true;
                    desk.order(order);
                    desk.pump(100);
                    desk.exchange.fill(0, most);
                    for _ in 0..held {
                        desk.pump(1_000);
                    }
                    desk.exchange.release_replies();
                    desk.pump(100);
                    desk.exchange.fill_all();
                    for _ in 0..10 {
                        desk.pump(1_000);
                    }
                    let (net, shown) = (desk.exchange.net, desk.shown());
                    let doubts = desk.doubts();
                    if net != shown || net != start + order {
                        wrong.push(format!("{case}: {net} at the broker, {shown} shown"));
                    }
                    if doubts > 0 {
                        log(&format!("DEAL FIRST {case}: asks for the acknowledgement"));
                        if comments == Comments::Kept {
                            wrong.push(format!(
                                "{case}: its deal was read, and it is still in doubt"
                            ));
                        }
                        if let Err(why) = desk.ack() {
                            wrong.push(format!("{case}: no acknowledgement: {why}"));
                        }
                    }
                    if !enters(&mut desk) {
                        wrong.push(format!("{case}: stuck, {:?}", desk.venue.entry_block()));
                    }
                    let end = flat_in_three(&mut desk);
                    wrong.extend(end.err().map(|why| format!("{case}: {why}")));
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// Acknowledged, and it goes out after all, a limit or at market, whole or in
/// part: shown at its true size, and the next exit closes all of it.
#[test]
fn an_acknowledged_order_that_turns_up_is_shown_and_closed_whole() {
    let mut wrong = Vec::new();
    for comments in KEPT {
        for (start, order) in [(0, 3), (1, 2), (2, -1), (1, -3)] {
            for late in [2_000, 9_000] {
                for most in [1, 3] {
                    for more in [0, 1] {
                        let case = format!(
                            "{comments:?}, {start}, {order}, {late} ms, {most}, more {more}"
                        );
                        let mut desk = Desk::new(start);
                        desk.exchange.comments = comments;
                        let answer = Answer::Code(10012, Some(late));
                        desk.exchange.answers.push_back(answer);
                        desk.order(order);
                        desk.pump(100);
                        if let Err(why) = desk.ack() {
                            log(&format!("ACK {case}: {why}"));
                            for _ in 0..15 {
                                desk.pump(100);
                            }
                            if let Err(why) = desk.ack() {
                                wrong.push(format!("{case}: no acknowledgement: {why}"));
                            }
                        }
                        if more != 0 {
                            desk.order(more);
                        }
                        for _ in 0..12 {
                            desk.pump(1_000);
                        }
                        let queued = desk.exchange.queue.len();
                        for at in 0..queued {
                            let at = at.min(desk.exchange.queue.len().saturating_sub(1));
                            if !desk.exchange.queue.is_empty() {
                                desk.exchange.fill(at, most);
                            }
                        }
                        desk.pump(100);
                        desk.pump(100);
                        let (net, shown) = (desk.exchange.net, desk.shown());
                        if net != shown {
                            wrong.push(format!("{case}: {net} at the broker, {shown} shown"));
                        }
                        desk.said.clear();
                        desk.exit(Exit::Flatten);
                        desk.settle();
                        wrong.extend(desk.flat().err().map(|why| format!("{case}: {why}")));
                    }
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// `last_error` -2 and -8 are read as "never sent". If one went out after all,
/// what is held is shown and one more press closes it.
#[test]
fn an_order_live_after_a_never_called_error_is_shown_and_can_be_closed() {
    let mut wrong = Vec::new();
    for code in [-2, -8, -1, -10_005] {
        for (start, order) in [(0, 1), (1, 1), (1, -2)] {
            for exit_first in [false, true] {
                let case = format!("{code}, {start}, {order}, exit first {exit_first}");
                let mut desk = Desk::new(start);
                let answer = Answer::LastError(code, Some(1_500));
                desk.exchange.answers.push_back(answer);
                desk.order(order);
                desk.pump(100);
                let doubted = desk.doubts() > 0;
                if doubted == [-2, -8].contains(&code) {
                    wrong.push(format!("{case}: in doubt {doubted}"));
                }
                if exit_first {
                    desk.exit(Exit::Flatten);
                }
                desk.settle();
                let (net, shown) = (desk.exchange.net, desk.shown());
                if exit_first {
                    log(&format!("NEVER CALLED {case}: ends {net}, shown {shown}"));
                }
                if net != shown {
                    wrong.push(format!("{case}: {net} at the broker, {shown} shown"));
                }
                let end = flat_in_three(&mut desk);
                wrong.extend(end.err().map(|why| format!("{case}: {why}")));
            }
        }
    }
    none_wrong(&wrong);
}

/// An order that went out behind an unclear answer fills in part, the
/// terminal logs out and in, and he presses: the rest is still waited for.
#[test]
fn the_rest_of_an_unclear_order_is_waited_for_after_a_log_in() {
    let mut wrong = Vec::new();
    for answer in [
        Answer::Out(10012, true),
        Answer::Out(10012, false),
        Answer::Timeout(Some(100)),
    ] {
        for (start, order) in [(0, 3), (1, -3)] {
            for log_out in [false, true] {
                let mut desk = Desk::new(start);
                desk.exchange.answers.push_back(answer);
                desk.order(order);
                for _ in 0..8 {
                    desk.pump(1_000);
                }
                desk.exchange.fill(0, 1);
                desk.pump(100);
                desk.exchange.logged_out = log_out;
                desk.pump(100);
                desk.exchange.logged_out = false;
                for _ in 0..4 {
                    desk.pump(100);
                }
                desk.said.clear();
                desk.exit(Exit::Flatten);
                desk.settle();
                if let Err(why) = desk.flat() {
                    wrong.push(format!(
                        "{answer:?}, {start}, {order}, logged out {log_out}: {why}"
                    ));
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// Acknowledged, and its deal comes after all with nothing on it to tell whose
/// it is, beside another order on the same side taken without a ticket.
#[test]
fn a_late_deal_of_an_acknowledged_order_beside_one_without_a_ticket() {
    let mut wrong = Vec::new();
    for comments in KEPT {
        for start in [0, 1, -1] {
            for (doubted, second) in [(1, 2), (2, 1), (1, 1), (-2, -1)] {
                for (late, wait) in [(9_000, 80), (9_000, 5), (3_000, 5)] {
                    for (parts, press_between) in [(1, false), (3, false), (1, true), (3, true)] {
                        let case = format!(
                            "{comments:?}, {start}, {doubted} then {second}, late {late}, \
                             {wait} frames, parts of {parts}, pressed between {press_between}"
                        );
                        let mut desk = Desk::new(start);
                        desk.exchange.comments = comments;
                        let answer = Answer::Code(10012, Some(late));
                        desk.exchange.answers.push_back(answer);
                        desk.order(doubted);
                        for _ in 0..wait {
                            desk.pump(100);
                        }
                        if let Err(why) = desk.ack() {
                            wrong.push(format!("{case}: no acknowledgement: {why}"));
                        }
                        desk.exchange.answers.push_back(Answer::NoTicket);
                        desk.order(second);
                        desk.pump(100);
                        // The late one goes out and is the first to fill.
                        for _ in 0..100 {
                            desk.pump(100);
                            if desk.exchange.queue.len() == 2 {
                                break;
                            }
                        }
                        if let Some(last) = desk.exchange.queue.len().checked_sub(1) {
                            desk.exchange.fill(last, parts);
                        }
                        desk.pump(100);
                        let (net, shown) = (desk.exchange.net, desk.shown());
                        if net != shown {
                            wrong.push(format!("{case}: {net} at the broker, {shown} shown"));
                        }
                        if press_between {
                            desk.exit(Exit::Flatten);
                        } else {
                            desk.settle();
                            let (net, shown) = (desk.exchange.net, desk.shown());
                            if net != shown || net != start + doubted + second {
                                wrong.push(format!("{case}: {net} filled, {shown} shown"));
                            }
                            desk.exit(Exit::Flatten);
                        }
                        desk.settle();
                        wrong.extend(desk.flat().err().map(|why| format!("{case}: {why}")));
                    }
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// The book and the broker disagree and nobody acknowledges: entries wait for
/// as long as it takes, one press still closes everything there is.
#[test]
fn an_unacknowledged_mismatch_never_holds_an_exit() {
    let mut wrong = Vec::new();
    for (what, stray, moved) in [("an order", 1, 0), ("a size", 0, 2), ("both", -1, 1)] {
        for start in [1, 2, -2] {
            for seconds in [3, 60, 600] {
                for exit in [Exit::Flatten, Exit::Close] {
                    let case = format!("{what}, {start}, {seconds} s, {exit:?}");
                    // A Close leaves a resting order alone, and it may fill.
                    if stray != 0 && matches!(exit, Exit::Close) {
                        continue;
                    }
                    let mut desk = Desk::new(start);
                    if stray != 0 {
                        desk.exchange.stray(stray);
                    }
                    desk.exchange.net += moved * start.signum();
                    for _ in 0..seconds {
                        desk.pump(1_000);
                    }
                    if desk.doubts() == 0 {
                        wrong.push(format!("{case}: no mismatch reported"));
                    }
                    if enters(&mut desk) {
                        wrong.push(format!("{case}: an entry went out"));
                    }
                    let before = desk.exchange.log.len();
                    desk.exit(exit);
                    desk.pump(100);
                    let sent = (desk.exchange.log[before..].iter()).any(|l| l.starts_with("close"));
                    desk.settle();
                    if !sent || desk.exchange.net != 0 || desk.shown() != 0 {
                        wrong.push(format!(
                            "{case}: sent at once {sent}, ends {}, shown {}: {}",
                            desk.exchange.net,
                            desk.shown(),
                            desk.log()
                        ));
                    }
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// Known limit, only looked at: a resting order fills in part between the
/// bridge's read of the orders and of the deals, then whole. Whether it is
/// still listed once the account is flat.
#[test]
fn a_resting_order_filled_during_a_read_is_only_looked_at() {
    for (first, last) in [(1, 1), (1, 2), (2, 1)] {
        let mut desk = Desk::new(0);
        desk.limit(first + last);
        desk.pump(100);
        desk.torn(|exchange| exchange.torn_state(0, first, true));
        desk.exchange.fill(0, last);
        desk.pump(100);
        desk.pump(100);
        assert_eq!(desk.shown(), desk.exchange.net);
        for _ in 0..3 {
            desk.exit(Exit::Flatten);
            desk.settle();
        }
        log(&format!(
            "STILL LISTED {first} then {last}: {} orders, idle {}, position {}",
            desk.venue.working_orders().len(),
            desk.venue.is_idle(),
            desk.shown()
        ));
        assert_eq!((desk.exchange.net, desk.shown()), (0, 0));
    }
}

/// A close taken without a ticket and dropped by the exchange, and the late
/// deal of an order in doubt on the same side: the deal is not the close's,
/// and what the close left open is said.
#[test]
fn a_late_deal_of_an_order_in_doubt_does_not_hide_a_dropped_close() {
    let mut wrong = Vec::new();
    for comments in KEPT {
        for acked in [false, true] {
            for (start, doubted, close) in [(3, 1, 1), (3, 1, 2), (3, 2, 1), (-3, 1, 1), (2, 1, 0)]
            {
                let case = format!(
                    "{comments:?}, acknowledged {acked}, {start}, order {doubted}, close {close}"
                );
                let mut desk = Desk::new(start);
                desk.exchange.comments = comments;
                let late = Answer::Code(10012, Some(11_000));
                desk.exchange.answers.push_back(late);
                desk.order(-start.signum() * doubted);
                desk.pump(100);
                // Longer than the exit waits for the unclear order.
                for _ in 0..80 {
                    desk.pump(100);
                }
                if acked && let Err(why) = desk.ack() {
                    wrong.push(format!("{case}: no acknowledgement: {why}"));
                }
                desk.said.clear();
                desk.exchange.answers.push_back(Answer::NoTicket);
                if close == 0 {
                    desk.exit(Exit::Flatten);
                } else {
                    desk.part(close);
                }
                desk.pump(100);
                let sent = desk.exchange.queue.len();
                if sent == 1 {
                    desk.exchange.drop_rest(0);
                }
                // The late order goes out, fills, and the wait for the close ends.
                for _ in 0..120 {
                    desk.pump(100);
                    desk.exchange.fill_all();
                }
                desk.pump(100);
                let (net, shown) = (desk.exchange.net, desk.shown());
                let said = desk.exit_said();
                log(&format!(
                    "DROPPED CLOSE {case}: sent {sent}, holds {net}, shown {shown}, said {said}: {:?}",
                    desk.said
                ));
                // Known: more than six seconds late, only a comment can tell
                // this deal from the close's.
                let named = matches!(comments, Comments::Kept | Comments::Cut(31));
                if !named && net == shown {
                    continue;
                }
                if net != shown || !said {
                    wrong.push(format!("{case}: holds {net}, shown {shown}, said {said}"));
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// The bridge dies before it answers a new order, and the trader acknowledges
/// it with the link still down, a Flatten waiting or not. The order may have
/// gone out and fill much later: the size stays true, nothing is stuck, and
/// one Flatten at a time closes it.
#[test]
fn an_order_acknowledged_while_the_link_is_down_stays_known() {
    let mut wrong = Vec::new();
    for start in [0, 3] {
        for order in [2, -1, -5] {
            for executed in [false, true] {
                for pressed in [false, true] {
                    for same in [false, true] {
                        for late in [0, 2_000, 5_000, 30_000] {
                            let case = format!(
                                "{start}, order {order}, executed {executed}, Flatten before {pressed}, same bridge {same}, fills after {late} ms"
                            );
                            let mut desk = Desk::new(start);
                            desk.order(order);
                            if pressed {
                                desk.exit(Exit::Flatten);
                            }
                            desk.exchange.mute = true;
                            if executed {
                                desk.exchange.accept();
                            }
                            let _never_read = desk.exchange.bridge.take_sent();
                            desk.exchange.bridge.disconnect();
                            desk.poll();
                            if let Err(why) = desk.ack() {
                                wrong.push(format!("{case}: no acknowledgement: {why}"));
                            }
                            desk.now += 1_000;
                            desk.poll();
                            let name = desk.exchange.new_session(same);
                            desk.exchange.bridge.connect(&name);
                            desk.poll();
                            for _ in 0..late / 500 {
                                desk.pump(500);
                            }
                            desk.settle();
                            let (net, shown) = (desk.exchange.net, desk.shown());
                            if net != shown {
                                wrong.push(format!("{case}: holds {net}, shown {shown}"));
                            }
                            if desk.venue.exit_waits() || desk.venue.in_flight() > 0 {
                                wrong.push(format!("{case}: still waits"));
                            }
                            if pressed && net != 0 {
                                log(&format!(
                                    "ACKNOWLEDGED OFFLINE {case}: ends {net}, said {}",
                                    desk.exit_said()
                                ));
                            }
                            let end = flat_in_three(&mut desk);
                            wrong.extend(end.err().map(|why| format!("{case}: {why}")));
                            if !enters(&mut desk) {
                                wrong.push(format!("{case}: no entry afterwards"));
                            }
                        }
                    }
                }
            }
        }
    }
    none_wrong(&wrong);
}

/// Another login's orders are not this one's: back on the first, the order is
/// still in doubt.
#[test]
fn a_doubt_waits_through_another_login() {
    let mut desk = Desk::new(2);
    desk.exchange.answers.push_back(Answer::Code(10012, None));
    desk.order(1);
    desk.pump(100);
    assert_eq!(desk.doubts(), 1);
    desk.exchange.other_login = true;
    for _ in 0..30 {
        desk.pump(500);
    }
    log(&format!("ANOTHER LOGIN: {} in doubt there", desk.doubts()));
    desk.exchange.other_login = false;
    for _ in 0..30 {
        desk.pump(500);
    }
    assert_eq!(desk.doubts(), 1, "back");
    assert!(!enters(&mut desk));
    assert_eq!(flat_in_three(&mut desk), Ok(()));
    assert_eq!(desk.ack(), Ok(()));
    assert!(enters(&mut desk));
}

/// The comment is cut inside the request's number, so that it is another
/// request's name: the first order is in doubt and closes follow until one's
/// number starts with the same digit.
#[test]
fn a_comment_cut_inside_its_number_is_only_looked_at() {
    let mut desk = Desk::new(200);
    desk.exchange.comments = Comments::Cut(22);
    desk.exchange.answers.push_back(Answer::Code(10012, None));
    desk.order(1);
    desk.pump(100);
    let mut closes = 0;
    while desk.doubts() > 0 && closes < 120 {
        desk.part(1);
        desk.pump(100);
        desk.exchange.fill_all();
        desk.pump(100);
        closes += 1;
    }
    log(&format!(
        "CUT INSIDE THE NUMBER: {} in doubt after {closes} closes, holds {}, shown {}",
        desk.doubts(),
        desk.exchange.net,
        desk.shown()
    ));
    assert_eq!(desk.exchange.net, desk.shown());
}
