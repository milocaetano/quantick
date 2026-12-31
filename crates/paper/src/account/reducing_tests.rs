// Long 4, an opposite order that only reduces, then something else takes the
// position off: what becomes of the order on a locked day.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::{Side, Trade};
use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{
    Bracket, Command, OrderIntent, RejectReason, TradeMode, VenueEvent, VenueText,
};

use super::super::lock_tests::{account_under, held_ladder, print};
use super::*;
use crate::fake_broker::{Script, broker};
use crate::scratch::ScratchDir;
use crate::trading_lock::{LockMode, LockRules};

const LOCKED: bool = true;

/// Long 4 at 100 under `bracket`, on the simulator or at a broker, the day
/// locked or not.
fn long_four(
    dir: &ScratchDir,
    mode: LockMode,
    locked: bool,
    at_broker: bool,
    bracket: Bracket,
) -> (PaperAccount, Rc<RefCell<Script>>) {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    // The trader's own lock is never only a warning: this one is.
    rules.daily_loss.enabled = locked && mode == LockMode::Warn;
    rules.daily_loss.limit_points = Decimal::ONE;
    let (mut account, lock) = account_under(dir, rules);
    account.set_lock_asset("LOCKX");
    let (venue, script) = broker(TradeMode::Demo);
    if at_broker {
        account.attach_broker(venue);
        account.seed(&print(0, 100));
    }
    let four = OrderIntent::market(Side::Buy, Decimal::from(4)).with_bracket(bracket);
    account.try_place_intent(four).expect("sent");
    shown(&mut account, print(1, 100));
    if locked && mode == LockMode::Refuse {
        lock.lock_now(account.lock_at()).expect("a date is told");
    }
    let _ = account.take_toast();
    (account, script)
}

/// A print, and two states of a broker after it.
fn shown(account: &mut PaperAccount, trade: Trade) {
    let ms = trade.timestamp_ms;
    account.on_trade(&trade);
    account.poll_broker(ms);
    account.poll_broker(ms + 1);
}

/// `account` answers to a new lock under `rules` from here on.
fn under(account: &mut PaperAccount, dir: &ScratchDir, rules: LockRules) -> LockHandle {
    let (_, lock) = account_under(dir, rules);
    account.set_trading_lock(lock.clone());
    account.set_lock_asset("LOCKX");
    lock
}

/// Every entry needs a stop within 10 points, or may be of `contracts` at most.
fn stop_rule(mode: LockMode) -> LockRules {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules
}

fn at_most(contracts: i64) -> LockRules {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::from(contracts);
    rules
}

fn rest(account: &mut PaperAccount, quantity: i64, price: i64) {
    let price = Decimal::from(price);
    let quantity = Decimal::from(quantity);
    let intent = if Some(price) > account.mark_price() {
        OrderIntent::limit(Side::Sell, quantity, price)
    } else {
        OrderIntent::stop(Side::Sell, quantity, price)
    };
    let events = account.try_place_intent(intent).expect("it only reduces");
    assert!(matches!(events[..], [VenueEvent::Placed(_)]), "{events:?}");
}

/// Bought positive, sold negative.
fn net(account: &PaperAccount) -> Decimal {
    (account.venue().position()).map_or(Decimal::ZERO, |open| match open.side {
        Side::Buy => open.quantity,
        Side::Sell => -open.quantity,
    })
}

fn close(account: &mut PaperAccount, quantity: i64) {
    let quantity = Decimal::from(quantity);
    let events = account.dispatch(Command::ClosePartial { quantity });
    account.handle_events(events);
}

#[test]
fn a_reduction_with_nothing_left_to_reduce_is_withdrawn_on_a_locked_day_alone() {
    // Mode, day locked, and whether the order goes.
    for (mode, locked, goes) in [
        (LockMode::Refuse, LOCKED, true),
        (LockMode::Refuse, !LOCKED, false),
        (LockMode::Warn, LOCKED, false),
        (LockMode::Warn, !LOCKED, false),
    ] {
        for at_broker in [false, true] {
            let name = format!("{mode:?} locked {locked} broker {at_broker}");
            let dir = ScratchDir::new("reducing-gone");
            let (mut account, _script) = long_four(&dir, mode, locked, at_broker, Bracket::none());
            rest(&mut account, 4, 105);
            // Losing a point on each: past the warned limit.
            close(&mut account, 1);
            shown(&mut account, print(2, 99));
            assert_eq!(account.working_orders().len(), 1, "{name}: 3 are held");
            close(&mut account, 3);
            shown(&mut account, print(3, 99));
            assert_eq!(account.working_orders().is_empty(), goes, "{name}");
            let toast = account.take_toast().unwrap_or_default();
            let words = match (goes, locked) {
                (true, _) => "the trading lock cancels order #2 (sell 4 @ 105)",
                (_, true) => "lock warning - order #2 (sell 4 @ 105) has nothing left",
                _ => "closed: LONG",
            };
            assert!(toast.contains(words), "{name}: {toast}");
            let late = toast.contains("may still fill it before the cancel arrives");
            assert_eq!(late, goes && at_broker, "{name}: {toast}");
            shown(&mut account, print(4, 99));
            assert_eq!(account.take_toast(), None, "{name}: said once");
            shown(&mut account, print(5, 105));
            let end = if goes { 0 } else { -4 };
            assert_eq!(net(&account), Decimal::from(end), "{name}");
        }
    }
}

#[test]
fn on_a_locked_day_one_print_past_the_exits_opens_nothing_on_the_simulator() {
    let whole = |stop| Bracket::whole(Some(Decimal::from(stop)), None);
    type Act = fn(&mut PaperAccount);
    let cases: [(&str, Bracket, Act, &[i64]); 5] = [
        (
            "a ladder's targets, then a limit past them",
            held_ladder(Side::Buy, 2, true),
            |account| rest(account, 4, 125),
            &[111, 121, 126],
        ),
        (
            "one print through both targets and the limit",
            held_ladder(Side::Buy, 2, true),
            |account| rest(account, 4, 125),
            &[126],
        ),
        (
            "a gap through a ladder's stops, a market sell on its way",
            held_ladder(Side::Buy, 2, false),
            |account| {
                let sell = OrderIntent::market(Side::Sell, Decimal::from(4));
                account.try_place_intent(sell).expect("it only reduces");
            },
            &[90],
        ),
        (
            "a whole stop, a market sell on its way",
            whole(95),
            |account| {
                let sell = OrderIntent::market(Side::Sell, Decimal::from(4));
                account.try_place_intent(sell).expect("it only reduces");
            },
            &[90],
        ),
        (
            "a close and a limit on the same print",
            Bracket::none(),
            |account| {
                rest(account, 4, 105);
                let _ = account.close_position();
            },
            &[106],
        ),
    ];
    for (name, bracket, act, prices) in cases {
        let dir = ScratchDir::new("reducing-print");
        let (mut account, _script) = long_four(&dir, LockMode::Refuse, LOCKED, false, bracket);
        act(&mut account);
        for (index, price) in prices.iter().enumerate() {
            account.on_trade(&print(10 + index as u64, *price));
            assert!(net(&account) >= Decimal::ZERO, "{name}: it opened");
        }
        assert_eq!(net(&account), Decimal::ZERO, "{name}");
        assert!(account.working_orders().is_empty(), "{name}");
    }
}

#[test]
fn an_order_larger_than_what_is_left_stays_and_never_opens_on_the_simulator() {
    let dir = ScratchDir::new("reducing-part-sim");
    let (mut account, _script) = long_four(&dir, LockMode::Refuse, LOCKED, false, Bracket::none());
    rest(&mut account, 4, 95);
    close(&mut account, 1);
    account.on_trade(&print(2, 100));
    let resting = account.working_orders()[0].clone();
    assert_eq!(
        resting.quantity,
        Decimal::from(4),
        "it still protects the 3"
    );
    account.on_trade(&print(3, 94));
    assert_eq!(net(&account), Decimal::ZERO, "it closed the 3 and no more");
    let toast = account.take_toast().unwrap_or_default();
    assert!(
        toast.contains("cancels order #2 (sell 1 @ 95), with nothing left to reduce"),
        "{toast}"
    );
}

#[test]
fn at_a_broker_what_a_larger_order_would_open_is_said_when_it_changes() {
    let dir = ScratchDir::new("reducing-part-broker");
    let (mut account, _script) = long_four(&dir, LockMode::Refuse, LOCKED, true, Bracket::none());
    rest(&mut account, 4, 95);
    for (agg_id, taken, words) in [
        (
            2,
            1,
            Some("larger than the 3 still open: filled whole it opens 1"),
        ),
        (3, 0, None),
        (
            4,
            2,
            Some("larger than the 1 still open: filled whole it opens 3"),
        ),
    ] {
        if taken > 0 {
            close(&mut account, taken);
        }
        shown(&mut account, print(agg_id, 100));
        let toast = account.take_toast();
        match words {
            Some(words) => {
                let toast = toast.unwrap_or_default();
                assert!(toast.contains(words), "{toast}");
            }
            None => assert_eq!(toast, None, "nothing changed"),
        }
        let order = account.working_orders()[0].clone();
        assert!(account.would_open(&order).is_some(), "a caller reads it");
    }
}

#[test]
fn at_a_broker_nothing_is_cancelled_before_a_second_read_or_in_doubt() {
    type Doubt = fn(&mut Script);
    let doubts: [(&str, Doubt); 4] = [
        ("the position does not read", |script| {
            script.position_unknown = true;
        }),
        ("not read again since the link came back", |script| {
            script.unread = true;
        }),
        ("the link is down", |script| {
            script.link = Some(quantick_trading::LinkState::Lost);
        }),
        ("an order is in doubt", |script| {
            script.reconcile.mismatches = vec![Mismatch {
                symbol: "LOCKX".to_owned(),
                ticket: None,
                kind: MismatchKind::OrderInDoubt {
                    tag: "q7".to_owned(),
                    side: Side::Buy,
                    volume: Decimal::ONE,
                    price: None,
                },
            }];
        }),
    ];
    for (name, doubt) in doubts {
        let dir = ScratchDir::new("reducing-doubt");
        let (mut account, script) =
            long_four(&dir, LockMode::Refuse, LOCKED, true, Bracket::none());
        rest(&mut account, 4, 105);
        let _ = account.close_position();
        doubt(&mut script.borrow_mut());
        account.on_trade(&print(2, 100));
        for ms in 0..5 {
            account.poll_broker(2_000 + ms);
        }
        let resting = account.working_orders()[0].clone();
        assert_eq!(account.would_open(&resting), None, "{name}: not known");
        let (reads, sent) = (script.borrow().state_reads, script.borrow().submits);
        *script.borrow_mut() = Script {
            state_reads: reads,
            submits: sent,
            ..Script::default()
        };
        for ms in 0..READS_AFTER_DOUBT {
            let left = account.working_orders().len();
            assert_eq!(left, 1, "{name}: {ms} reads may still be of a log-in");
            account.poll_broker(3_000 + i64::try_from(ms).expect("a few"));
        }
        account.poll_broker(3_100);
        assert!(account.working_orders().is_empty(), "{name}: read again");
    }
    let dir = ScratchDir::new("reducing-second-read");
    let (mut account, script) = long_four(&dir, LockMode::Refuse, LOCKED, true, Bracket::none());
    rest(&mut account, 4, 105);
    let _ = account.close_position();
    script.borrow_mut().silent = true;
    account.on_trade(&print(2, 100));
    account.poll_broker(2_000);
    assert_eq!(account.working_orders().len(), 1, "one read shows it flat");
    script.borrow_mut().silent = false;
    account.poll_broker(2_001);
    assert!(account.working_orders().is_empty(), "the second did too");
}

/// #2767: a broker's list lacks the position with no fill that closed it, once,
/// twice, for a minute, across a lost link and a log-in: the exit stays, and
/// that is said once. The fill read, it goes.
#[test]
fn at_a_broker_an_exit_stays_until_a_fill_shows_that_its_position_closed() {
    let dir = ScratchDir::new("reducing-unproven");
    let (mut account, script) = long_four(&dir, LockMode::Refuse, LOCKED, true, Bracket::none());
    rest(&mut account, 4, 95);
    let mut now = 2_000;
    let mut reads = |account: &mut PaperAccount, count: u64| {
        (0..count)
            .filter_map(|_| {
                now += 1;
                account.poll_broker(now);
                account.take_toast()
            })
            .collect::<Vec<_>>()
    };
    for wrong in [1, 2, 30] {
        script.borrow_mut().hide_position(true);
        let said = reads(&mut account, wrong);
        assert_eq!(said.len(), usize::from(wrong > READS_FOR_FILL), "{said:?}");
        for words in &said {
            assert!(
                words.contains("no fill shows that it closed: order #2 (sell 4 @ 95) stays"),
                "{words}"
            );
        }
        let resting = account.working_orders()[0].clone();
        assert_eq!(account.would_open(&resting), None, "not known");
        script.borrow_mut().hide_position(false);
        reads(&mut account, 2);
        assert_eq!(account.working_orders().len(), 1, "after {wrong}");
    }
    script.borrow_mut().hide_position(true);
    script.borrow_mut().link = Some(quantick_trading::LinkState::Lost);
    reads(&mut account, 5);
    script.borrow_mut().link = None;
    reads(&mut account, 10);
    assert_eq!(account.working_orders().len(), 1, "back, and still wrong");
    script.borrow_mut().unproven = false;
    let said = reads(&mut account, 5).join(" ");
    assert!(account.working_orders().is_empty(), "its fill was read");
    assert!(said.contains("the trading lock cancels order #2"), "{said}");
}

/// Said while a position on its own side is listed, and again once that one is
/// gone too: nobody may take the first word for the second. A second exit is
/// named as well.
#[test]
fn an_exit_that_stays_is_said_again_when_the_next_position_goes() {
    let dir = ScratchDir::new("reducing-unproven-again");
    let (mut account, script) = long_four(&dir, LockMode::Warn, LOCKED, true, Bracket::none());
    rest(&mut account, 4, 95);
    rest(&mut account, 1, 105);
    let turn = OrderIntent::market(Side::Sell, Decimal::from(6));
    account.try_place_intent(turn).expect("a lock that warns");
    script.borrow_mut().unproven = true;
    shown(&mut account, print(2, 100));
    assert_eq!(net(&account), Decimal::from(-2));
    let mut now = 2_000;
    let mut stays = |account: &mut PaperAccount| {
        let mut said = Vec::new();
        for _ in 0..12 {
            now += 1;
            account.poll_broker(now);
            said.extend(account.take_toast().filter(|said| said.contains("stays")));
        }
        said
    };
    for (hidden, why) in [
        (false, "a position these exits only add to"),
        (true, "lists no position"),
    ] {
        script.borrow_mut().flat = hidden;
        let said = stays(&mut account);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains(why), "{said:?}");
        for exit in ["sell 4 @ 95", "sell 1 @ 105"] {
            assert!(said[0].contains(exit), "{said:?}");
        }
    }
    assert_eq!(account.working_orders().len(), 2);
}

fn refuse_a_cancel(account: &mut PaperAccount, script: &RefCell<Script>) {
    let no = RejectReason::Venue {
        code: None,
        message: VenueText::new("Market closed"),
        request: Some(VenueRequest::Cancel),
    };
    script.borrow_mut().said = vec![VenueEvent::Rejected(no)];
    account.poll_broker(3_000);
}

/// What was said or tried under one lock does not stand for the next: a cancel
/// that was refused goes again, and an order only named in warn mode goes.
#[test]
fn an_order_still_resting_when_the_day_is_locked_again_is_cancelled() {
    // The mode of the first lock, and whether the day is locked under each after.
    for (first, locks) in [
        (LockMode::Warn, &[LOCKED][..]),
        (LockMode::Refuse, &[!LOCKED, LOCKED][..]),
    ] {
        let dir = ScratchDir::new("reducing-again");
        let (mut account, script) = long_four(&dir, first, LOCKED, true, Bracket::none());
        rest(&mut account, 4, 105);
        script.borrow_mut().loses_cancels = true;
        let _ = account.close_position();
        shown(&mut account, print(2, 99));
        refuse_a_cancel(&mut account, &script);
        script.borrow_mut().loses_cancels = false;
        for (index, locked) in locks.iter().enumerate() {
            assert_eq!(account.working_orders().len(), 1, "{first:?}: it rests");
            let lock = under(&mut account, &dir, LockRules::default());
            if *locked {
                lock.lock_now(account.lock_at()).expect("a date is told");
            }
            shown(&mut account, print(4 + index as u64, 99));
        }
        assert!(account.working_orders().is_empty(), "{first:?}");
    }
}

#[test]
fn a_broker_that_fills_first_or_refuses_the_cancel_is_said_and_no_close_goes() {
    for (refused, fills) in [(false, true), (true, false), (true, true)] {
        let dir = ScratchDir::new("reducing-late");
        let (mut account, script) =
            long_four(&dir, LockMode::Refuse, LOCKED, true, Bracket::none());
        rest(&mut account, 4, 105);
        let _ = account.close_position();
        script.borrow_mut().loses_cancels = true;
        shown(&mut account, print(2, 100));
        let toast = account.take_toast().unwrap_or_default();
        assert!(toast.contains("the trading lock cancels"), "{toast}");
        if refused {
            refuse_a_cancel(&mut account, &script);
            let toast = account.take_toast().unwrap_or_default();
            let words = "the cancel of order #2 (sell 4 @ 105) did not go through";
            assert!(toast.contains(words), "{toast}");
        }
        if fills {
            shown(&mut account, print(3, 105));
            assert_eq!(net(&account), Decimal::from(-4), "the broker was first");
            let toast = account.take_toast().unwrap_or_default();
            let words = "order #2 (sell 4 @ 105) filled before its cancel took effect, and a short position is open";
            assert!(toast.contains(words), "{toast}");
        }
        assert_eq!(account.venue().in_flight(), 0, "no close was sent");
    }
}

/// The lock may count another order beside it; what the order alone would do
/// decides whether it is one more way out.
#[test]
fn a_reduction_beside_others_is_withdrawn_too() {
    type Act = fn(&mut PaperAccount);
    type Orders = [(i64, i64); 2];
    let cases: [(&str, Orders, Act); 3] = [
        (
            "two targets, 1 closed, the first moved",
            [(2, 110), (2, 120)],
            |account| {
                close(account, 1);
                shown(account, print(2, 100));
                let first = account.working_orders()[0].id;
                account.amend_order_price(first, Decimal::from(108));
            },
        ),
        ("a target and a stop by hand", [(4, 110), (4, 90)], |_| {}),
        (
            "moved while flat, and again over a new position",
            [(4, 110), (4, 120)],
            |account| {
                let move_all = |account: &mut PaperAccount, by: i64| {
                    for order in account.working_orders().to_vec() {
                        let price = order.price.expect("it rests") + Decimal::from(by);
                        account.amend_order_price(order.id, price);
                    }
                };
                let _ = account.close_position();
                shown(account, print(2, 100));
                move_all(account, 1);
                let again = OrderIntent::market(Side::Buy, Decimal::from(4));
                account.try_place_intent(again).expect("the day is open");
                shown(account, print(3, 100));
                move_all(account, 1);
            },
        ),
    ];
    for (name, orders, act) in cases {
        for at_broker in [false, true] {
            let dir = ScratchDir::new("reducing-beside");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            for (quantity, price) in orders {
                rest(&mut account, quantity, price);
            }
            act(&mut account);
            let lock = account.trading_lock().expect("one is set").clone();
            lock.lock_now(account.lock_at()).expect("a date is told");
            let _ = account.close_position();
            shown(&mut account, print(4, 100));
            assert!(account.working_orders().is_empty(), "{name} {at_broker}");
        }
    }
}

/// A broker may be faster than any cancel; the simulator waits for the lock's word.
#[test]
fn a_reduction_that_opened_a_position_before_a_cancel_went_is_said_once() {
    for (locked, why) in [
        (LOCKED, "against the trading lock"),
        (!LOCKED, "this entry carries no stop"),
    ] {
        for at_broker in [false, true] {
            let name = format!("locked {locked} broker {at_broker}");
            let dir = ScratchDir::new("reducing-first");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, locked, at_broker, Bracket::none());
            if !locked {
                under(&mut account, &dir, stop_rule(LockMode::Refuse));
            }
            rest(&mut account, 4, 95);
            let _ = account.close_position();
            shown(&mut account, print(2, 90));
            let (end, words) = if at_broker {
                let words = "order #2 (sell 4 @ 95) filled, and a short position is open against";
                (-4, words)
            } else {
                (0, "the trading lock cancels order #2 (sell 4 @ 95)")
            };
            assert_eq!(net(&account), Decimal::from(end), "{name}");
            let toast = account.take_toast().unwrap_or_default();
            assert!(toast.contains(words), "{name}: {toast}");
            assert!(!at_broker || toast.contains(why), "{name}: {toast}");
            shown(&mut account, print(3, 90));
            assert_eq!(account.take_toast(), None, "{name}: said once");
        }
    }
}

/// #2758: the day is open, and the order's own terms decide.
#[test]
fn an_exit_left_resting_is_judged_as_the_entry_it_has_become() {
    // The rules, whether it goes, and what is said.
    let cases = [
        (
            "no stop",
            stop_rule(LockMode::Refuse),
            true,
            Some(
                "cancels order #2 (sell 4 @ 105), with nothing left to reduce: this entry carries no stop",
            ),
        ),
        (
            "no stop, only a warning",
            stop_rule(LockMode::Warn),
            false,
            Some("lock warning - order #2 (sell 4 @ 105) has nothing left"),
        ),
        (
            "too large",
            at_most(3),
            true,
            Some("nothing left to reduce: a working order of 4 goes whole or not at all ("),
        ),
        ("the size allowed", at_most(4), false, None),
        ("no rule", LockRules::default(), false, None),
    ];
    for (name, rules, goes, words) in cases {
        for at_broker in [false, true] {
            let name = format!("{name}, broker {at_broker}");
            let dir = ScratchDir::new("reducing-judged");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            under(&mut account, &dir, rules.clone());
            rest(&mut account, 4, 105);
            close(&mut account, 1);
            shown(&mut account, print(2, 100));
            assert_eq!(account.working_orders().len(), 1, "{name}: 3 are held");
            let _ = account.take_toast();
            close(&mut account, 3);
            shown(&mut account, print(3, 100));
            assert_eq!(account.working_orders().is_empty(), goes, "{name}");
            let toast = account.take_toast().unwrap_or_default();
            match words {
                Some(words) => assert!(toast.contains(words), "{name}: {toast}"),
                None => assert!(!toast.contains("nothing left"), "{name}: {toast}"),
            }
            shown(&mut account, print(4, 100));
            assert_eq!(account.take_toast(), None, "{name}: said once");
            shown(&mut account, print(5, 105));
            let end = if goes { 0 } else { -4 };
            assert_eq!(net(&account), Decimal::from(end), "{name}");
        }
    }
}

/// A reversal resting was allowed to open for what the position leaves of it: an
/// exit that would take the position first is still judged beside it.
#[test]
fn an_exit_beside_a_resting_reversal_is_judged_with_it() {
    for at_broker in [false, true] {
        for (resting, goes) in [(8, false), (4, true)] {
            let dir = ScratchDir::new("reducing-reversal");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            rest(&mut account, resting, 110);
            under(&mut account, &dir, at_most(4));
            let stop = OrderIntent::stop(Side::Sell, Decimal::from(4), Decimal::from(95));
            let went = account.try_place_intent(stop).is_ok();
            assert_eq!(went, goes, "beside {resting}, broker {at_broker}");
        }
    }
}

/// #2737: at most 4, long 4, a sell of 8 rests and may open 4. The position gone
/// another way, it would open 8.
#[test]
fn a_resting_reversal_opens_no_more_than_the_lock_let_go() {
    let warns = LockRules {
        mode: LockMode::Warn,
        ..at_most(4)
    };
    // The rules, whether it goes once the position is gone, and what is said.
    let cases = [
        (
            at_most(4),
            true,
            Some("cancels order #2 (sell 8 @ 105), with nothing left to reduce: a working order"),
        ),
        (
            warns,
            false,
            Some("lock warning - order #2 (sell 8 @ 105) has nothing left"),
        ),
        (at_most(8), false, None),
        (LockRules::default(), false, None),
    ];
    for (rules, goes, words) in cases {
        for at_broker in [false, true] {
            let name = format!("{:?}, broker {at_broker}", rules.max_size);
            let dir = ScratchDir::new("reversal-gone");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            rest(&mut account, 8, 105);
            under(&mut account, &dir, rules.clone());
            shown(&mut account, print(2, 100));
            assert_eq!(account.working_orders().len(), 1, "{name}: as let go");
            let _ = account.take_toast();
            let _ = account.close_position();
            shown(&mut account, print(3, 100));
            assert_eq!(account.working_orders().is_empty(), goes, "{name}");
            let toast = account.take_toast().unwrap_or_default();
            match words {
                Some(words) => assert!(toast.contains(words), "{name}: {toast}"),
                None => assert!(!toast.contains("nothing left"), "{name}: {toast}"),
            }
            shown(&mut account, print(4, 100));
            assert_eq!(account.take_toast(), None, "{name}: said once");
            shown(&mut account, print(5, 105));
            let end = if goes { 0 } else { -8 };
            assert_eq!(net(&account), Decimal::from(end), "{name}");
        }
    }
}

/// What a broker does with the cancel is said of a reversal too, and one that
/// still rests goes once the day is locked.
#[test]
fn a_reversal_whose_cancel_is_late_or_refused_is_still_followed() {
    for (refused, fills) in [(false, true), (true, true), (true, false)] {
        let dir = ScratchDir::new("reversal-late");
        let (mut account, script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, true, Bracket::none());
        rest(&mut account, 8, 105);
        let lock = under(&mut account, &dir, at_most(4));
        let _ = account.close_position();
        script.borrow_mut().loses_cancels = true;
        shown(&mut account, print(2, 100));
        let toast = account.take_toast().unwrap_or_default();
        assert!(
            toast.contains("the trading lock cancels order #2"),
            "{toast}"
        );
        shown(&mut account, print(3, 100));
        let said = |account: &mut PaperAccount, words: &str| {
            let toast = account.take_toast().unwrap_or_default();
            assert!(toast.contains(words), "refused {refused}: {toast}");
        };
        if refused {
            refuse_a_cancel(&mut account, &script);
            said(
                &mut account,
                "the cancel of order #2 (sell 8 @ 105) did not go through",
            );
        }
        if fills {
            shown(&mut account, print(4, 105));
            assert_eq!(net(&account), Decimal::from(-8), "the broker was first");
            said(
                &mut account,
                "order #2 (sell 8 @ 105) filled before its cancel took effect",
            );
        } else {
            script.borrow_mut().loses_cancels = false;
            lock.lock_now(account.lock_at()).expect("a date is told");
            shown(&mut account, print(4, 100));
            assert!(account.working_orders().is_empty(), "locked, it goes");
        }
    }
}

/// Filled with the close, before the lock was asked again, it is said.
#[test]
fn a_reversal_that_opened_more_before_a_cancel_went_is_said() {
    for (closes, held) in [(true, -8), (false, -4)] {
        let dir = ScratchDir::new("reversal-first");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, true, Bracket::none());
        rest(&mut account, 8, 95);
        under(&mut account, &dir, at_most(4));
        if closes {
            let _ = account.close_position();
        }
        shown(&mut account, print(2, 90));
        assert_eq!(net(&account), Decimal::from(held));
        let toast = account.take_toast().unwrap_or_default();
        let words = "order #2 (sell 8 @ 95) filled, and a short position is open against";
        assert_eq!(toast.contains(words), closes, "{toast}");
    }
}

/// A broker fills in parts: a reversal of 8 let go to open 4 is no news while
/// what is left of it and what is open on its side are no more than that.
#[test]
fn what_is_left_of_a_reversal_filled_in_part_counts_what_is_open() {
    // What is open on its side, what is left of it, what it was let go to open.
    for (held, left, let_go, does) in [
        (0, 4, 4, Filled::Reduces),
        (1, 3, 4, Filled::Reduces),
        (0, 5, 4, Filled::Opens),
        (4, 4, 4, Filled::Opens),
        (2, 6, 4, Filled::Opens),
        (0, 4, 0, Filled::Opens),
        (4, 4, 0, Filled::Opens),
    ] {
        let name = format!("{held} open, {left} left, {let_go} let go");
        let dir = ScratchDir::new("reversal-parts");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, true, Bracket::none());
        rest(&mut account, 8, 105);
        let order = Order {
            quantity: Decimal::from(left),
            ..account.working_orders()[0].clone()
        };
        let _ = account.close_position();
        shown(&mut account, print(2, 100));
        if held > 0 {
            let sell = OrderIntent::market(Side::Sell, Decimal::from(held));
            account.try_place_intent(sell).expect("the day is open");
            shown(&mut account, print(3, 100));
        }
        assert_eq!(net(&account), Decimal::from(-held), "{name}");
        let now = account.filled_whole(&order, Decimal::from(let_go));
        assert_eq!(now, does, "{name}");
    }
}

/// The position may be stopped out first, and no broker caps what rests.
#[test]
fn an_order_against_the_position_rests_no_larger_than_the_size_allowed() {
    for at_broker in [false, true] {
        let dir = ScratchDir::new("reversal-sized");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
        under(&mut account, &dir, at_most(4));
        rest(&mut account, 8, 105);
        let resting = account.working_orders()[0].quantity;
        assert_eq!(resting, Decimal::from(4), "broker {at_broker}");
    }
}

/// What it was let go to open it opens, also on a day locked since; a smaller
/// position lets it open more, and that is stopped or said.
#[test]
fn a_reversal_of_a_smaller_position_closes_what_is_left() {
    for (closed, locked, held) in [(0, LOCKED, -4), (0, !LOCKED, -4), (1, !LOCKED, 0)] {
        for at_broker in [false, true] {
            let name = format!("{closed} closed, locked {locked}, broker {at_broker}");
            let dir = ScratchDir::new("reversal-part");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            rest(&mut account, 8, 105);
            let lock = under(&mut account, &dir, at_most(4));
            if locked {
                lock.lock_now(account.lock_at()).expect("a date is told");
            }
            if closed > 0 {
                close(&mut account, closed);
            }
            shown(&mut account, print(2, 100));
            let toast = account.take_toast().unwrap_or_default();
            let said = toast.contains("larger than the 3 still open: filled whole it opens 5");
            assert_eq!(said, at_broker && closed > 0, "{name}: {toast}");
            let resting = account.working_orders()[0].clone();
            assert_eq!(resting.quantity, Decimal::from(8), "{name}: whole");
            shown(&mut account, print(3, 106));
            // A broker fills it whole: the 4 it was let go for and one more.
            let held = if at_broker && closed > 0 { -5 } else { held };
            assert_eq!(net(&account), Decimal::from(held), "{name}");
        }
    }
}

/// One print takes the close by hand and the reversal: the close goes, and what
/// may open waits for the lock. Allowed whole, it fills on that print.
#[test]
fn a_reversal_on_the_print_of_a_close_opens_nothing_it_may_not() {
    for (allowed, held) in [(4, 0), (8, -8)] {
        let dir = ScratchDir::new("reversal-print");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, false, Bracket::none());
        rest(&mut account, 8, 105);
        under(&mut account, &dir, at_most(allowed));
        let _ = account.close_position();
        for agg_id in [2, 3] {
            account.on_trade(&print(agg_id, 106));
            assert_eq!(net(&account), Decimal::from(held), "at most {allowed}");
        }
        assert!(account.working_orders().is_empty(), "at most {allowed}");
    }
}

/// Let go by its own terms, it goes once no entry does.
#[test]
fn an_exit_the_lock_left_resting_goes_when_the_day_is_locked() {
    for at_broker in [false, true] {
        let dir = ScratchDir::new("reducing-later");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
        let lock = under(&mut account, &dir, at_most(4));
        rest(&mut account, 4, 105);
        let _ = account.close_position();
        shown(&mut account, print(2, 100));
        assert_eq!(account.working_orders().len(), 1, "it may open");
        lock.lock_now(account.lock_at()).expect("a date is told");
        shown(&mut account, print(3, 100));
        assert!(account.working_orders().is_empty(), "broker {at_broker}");
    }
}

/// A print that takes the position and reaches the order opens nothing before
/// the lock was asked; with no lock on it fills as it always did.
#[test]
fn one_print_past_the_close_and_the_exit_waits_for_the_lock_on_the_simulator() {
    // The rules, and what is held after that print and after the next.
    for (rules, held) in [
        (stop_rule(LockMode::Refuse), [0, 0]),
        (at_most(4), [0, -4]),
        (LockRules::default(), [-4, -4]),
    ] {
        let dir = ScratchDir::new("reducing-same-print");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, false, Bracket::none());
        under(&mut account, &dir, rules);
        rest(&mut account, 4, 105);
        let _ = account.close_position();
        for (index, held) in held.into_iter().enumerate() {
            account.on_trade(&print(2 + index as u64, 106));
            assert_eq!(net(&account), Decimal::from(held), "print {index}");
        }
    }
}

/// A target and a stop placed by hand, each for the whole position: both go on a
/// day no entry does, and the one left never opens.
#[test]
fn a_stop_and_a_target_by_hand_rest_beside_each_other_on_a_locked_day() {
    for at_broker in [false, true] {
        for hit in [111, 89] {
            let name = format!("broker {at_broker}, {hit}");
            let dir = ScratchDir::new("reducing-both");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, LOCKED, at_broker, Bracket::none());
            rest(&mut account, 4, 110);
            rest(&mut account, 4, 90);
            shown(&mut account, print(2, hit));
            assert_eq!(net(&account), Decimal::ZERO, "{name}");
            assert!(account.working_orders().is_empty(), "{name}");
            shown(&mut account, print(3, 200 - hit));
            assert_eq!(net(&account), Decimal::ZERO, "{name}");
        }
    }
}

#[test]
fn an_order_that_went_as_an_entry_is_left_alone() {
    // Placed flat, with the day open; and one repriced as the entry it became.
    let dir = ScratchDir::new("reducing-entry");
    let (mut account, lock) = account_under(&dir, LockRules::default());
    account.set_lock_asset("LOCKX");
    let at = |quantity, price| {
        OrderIntent::limit(Side::Sell, Decimal::from(quantity), Decimal::from(price))
    };
    account.try_place_intent(at(1, 120)).expect("an entry");
    let buy = OrderIntent::market(Side::Buy, Decimal::from(4));
    account.try_place_intent(buy).expect("an entry");
    account.on_trade(&print(1, 100));
    account.try_place_intent(at(3, 105)).expect("it reduces");
    let _ = account.close_position();
    account.on_trade(&print(2, 100));
    let moved = account.working_orders()[1].id;
    let events = account.amend_order_price(moved, Decimal::from(106));
    assert!(matches!(events[..], [VenueEvent::Updated(_)]), "{events:?}");
    lock.lock_now(account.lock_at()).expect("a date is told");
    account.on_trade(&print(3, 100));
    assert_eq!(account.working_orders().len(), 2);
}

#[test]
fn an_order_that_fills_only_while_flat_is_judged_as_an_entry() {
    for (locked, goes) in [(LOCKED, false), (!LOCKED, true)] {
        let dir = ScratchDir::new("reducing-flat-only");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, locked, false, Bracket::none());
        let price = Decimal::from(105);
        let events = account.apply_strategy_command(Command::PlaceLimit {
            side: Side::Sell,
            quantity: Decimal::from(4),
            price,
            bracket: Bracket::none(),
            cancel_at: None,
            flat_only: true,
        });
        assert_eq!(
            matches!(events[..], [VenueEvent::Placed(_)]),
            goes,
            "a strategy's"
        );
        let intent = OrderIntent::limit(Side::Sell, Decimal::from(4), price).only_when_flat();
        assert_eq!(
            account.try_place_intent(intent).is_ok(),
            goes,
            "a named one"
        );
        assert_eq!(account.working_orders().len(), if goes { 2 } else { 0 });
    }
}

/// #2737: a close on its way takes the position, so an order resting on the
/// other side closes nothing and opens beside one that fills only while flat.
#[test]
fn an_order_that_fills_only_while_flat_counts_the_others_beside_a_close() {
    for (closing, plain, goes) in [
        (true, true, false),
        (true, false, false),
        (false, true, true),
        (false, false, true),
    ] {
        let dir = ScratchDir::new("reducing-flat-beside");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, false, Bracket::none());
        under(&mut account, &dir, at_most(2));
        if closing {
            let _ = account.close_position();
        }
        let sell = |price| OrderIntent::limit(Side::Sell, Decimal::TWO, Decimal::from(price));
        let mut first = sell(110);
        first.flat_only = !plain;
        assert!(account.try_place_intent(first).is_ok());
        let mut second = sell(105);
        second.flat_only = true;
        let went = account.try_place_intent(second).is_ok();
        assert_eq!(went, goes, "closing {closing}, plain {plain}");
        for (agg_id, price) in [(2, 100), (3, 106), (4, 111)] {
            account.on_trade(&print(agg_id, price));
            assert!(net(&account) >= Decimal::from(-2), "closing {closing}");
        }
    }
}

/// #2737: an order that went as an entry from flat rests on beside a position the
/// other way, and nothing judges it again once that one is closed.
#[test]
fn an_order_that_fills_only_while_flat_counts_the_entries_that_rest() {
    for at_broker in [false, true] {
        for (allowed, goes) in [(4, false), (8, true)] {
            let dir = ScratchDir::new("reducing-flat-entry");
            let (mut account, _script) =
                long_four(&dir, LockMode::Refuse, !LOCKED, at_broker, Bracket::none());
            let _ = account.close_position();
            shown(&mut account, print(2, 100));
            under(&mut account, &dir, at_most(allowed));
            rest(&mut account, 4, 110);
            let buy = OrderIntent::market(Side::Buy, Decimal::from(4));
            account.try_place_intent(buy).expect("it closes nothing");
            shown(&mut account, print(3, 100));
            let sell = OrderIntent::limit(Side::Sell, Decimal::from(4), Decimal::from(105));
            let went = account.try_place_intent(sell.only_when_flat()).is_ok();
            assert_eq!(went, goes, "broker {at_broker}, at most {allowed}");
            let _ = account.close_position();
            for (agg_id, price) in [(4, 100), (5, 106), (6, 111)] {
                shown(&mut account, print(agg_id, price));
                assert!(net(&account) >= Decimal::from(-allowed), "{at_broker}");
            }
        }
    }
}

/// The orders beside it close the position first: they are not added to it.
#[test]
fn an_order_that_fills_only_while_flat_is_measured_from_flat() {
    for (quantity, goes) in [(4, true), (5, false)] {
        let dir = ScratchDir::new("reducing-flat-size");
        let (mut account, _script) =
            long_four(&dir, LockMode::Refuse, !LOCKED, false, Bracket::none());
        rest(&mut account, 4, 110);
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::from(4);
        let (_, lock) = account_under(&dir, rules);
        account.set_trading_lock(lock);
        account.set_lock_asset("LOCKX");
        let intent = OrderIntent::limit(Side::Sell, Decimal::from(quantity), Decimal::from(120));
        let placed = account.try_place_intent(intent.only_when_flat());
        let whole =
            placed.is_ok() && account.working_orders()[1].quantity == Decimal::from(quantity);
        assert_eq!(whole, goes, "{quantity}");
    }
}
