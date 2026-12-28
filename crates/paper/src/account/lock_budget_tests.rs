// The account's doors under what is left of the day (1000 / 250 / 100,
// max 2): an entry over the size allowed goes trimmed at every door, a
// reversal keeps its close whole, and an open loss 100 past the limit
// flattens the account once — on SIM and through a broker route alike.

use super::super::auto_flatten::{LONGEST_STEP_MS, LockCloseNotice, RESULT_WAIT_MS};
use super::*;
use crate::route::Route;
use crate::trading_lock::LockRule;

/// Max size 2 and the daily loss limit at its defaults, in `mode`.
fn budget_rules(mode: LockMode) -> LockRules {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.max_size.enabled = true;
    rules.daily_loss.enabled = true;
    rules
}

/// A SIM account marked at 10000 under `rules`.
fn account_at_10000(dir: &ScratchDir, rules: LockRules) -> (PaperAccount, LockHandle) {
    let (mut account, lock) = account_under(dir, rules);
    account.seed(&print(1, 10_000));
    (account, lock)
}

/// Lose `points` on one contract round trip at 10000, journaled as any
/// close, ending flat and marked where it closed.
fn lose(account: &mut PaperAccount, points: i64) {
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    let _ = account.close_position();
    account.on_trade(&print(3, 10_000 - points));
    assert!(account.position_summary().is_none(), "the loss closed");
    let _ = account.take_toast();
}

fn held(account: &PaperAccount) -> Decimal {
    account
        .position_summary()
        .map_or(Decimal::ZERO, |open| open.quantity)
}

#[test]
fn an_entry_over_what_the_day_has_left_goes_trimmed_at_every_door() {
    // Each row at day -600, 2 asked: 400 left allows 1.
    let cases: [(&str, LockMode, Door, i64, &str); 5] = [
        (
            "a market buy",
            LockMode::Refuse,
            |account| account.market(Side::Buy, Decimal::from(9400), Bracket::none(), &env(2)),
            1,
            "SIM: trimmed to 1 by the lock",
        ),
        (
            "a named buy",
            LockMode::Refuse,
            |account| {
                let intent = OrderIntent::market(Side::Buy, Decimal::TWO);
                account.try_place_intent(intent).is_ok()
            },
            1,
            "SIM: trimmed to 1 by the lock",
        ),
        (
            "a resting buy",
            LockMode::Refuse,
            |account| {
                let price = Decimal::from(9300);
                account.place_resting(Side::Buy, EntryKind::Limit, price, Bracket::none(), &env(2))
            },
            1,
            "SIM: trimmed to 1 by the lock",
        ),
        (
            "a strategy's buy",
            LockMode::Refuse,
            |account| {
                let events = account.apply_strategy_command(Command::PlaceMarket {
                    side: Side::Buy,
                    quantity: Decimal::TWO,
                    bracket: Bracket::none(),
                });
                !matches!(events.as_slice(), [VenueEvent::Rejected(_)])
            },
            1,
            "SIM: trimmed to 1 by the lock",
        ),
        (
            "a market buy in warn mode goes whole",
            LockMode::Warn,
            |account| account.market(Side::Buy, Decimal::from(9400), Bracket::none(), &env(2)),
            2,
            "SIM: lock warning - would be trimmed to 1 by the lock",
        ),
    ];
    for (name, mode, door, quantity, said) in cases {
        let dir = ScratchDir::new("account-lock-trim");
        let (mut account, _lock) = account_at_10000(&dir, budget_rules(mode));
        lose(&mut account, 600);
        assert!(door(&mut account), "{name} goes");
        let toast = account.take_toast().unwrap_or_default();
        assert!(toast.starts_with(said), "{name}: {toast}");
        account.on_trade(&print(4, 9400));
        let working: Decimal = (account.working_orders().iter())
            .map(|order| order.quantity)
            .sum();
        assert_eq!(held(&account) + working, Decimal::from(quantity), "{name}");
    }
}

/// One contract with a target alone, then one with a stop at `stop`.
fn half_stopped(target: i64, stop: i64) -> Bracket {
    let part = |stop: Option<i64>| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(target)),
    };
    Bracket::ladder(&[part(None), part(Some(stop))]).expect("two parts")
}

/// #2741: the contract trimmed off is the one without a stop.
#[test]
fn a_trimmed_ladder_keeps_its_stop_at_every_door() {
    let doors: [(&str, Door); 4] = [
        ("a market buy", |account| {
            let price = Decimal::from(9400);
            account.market(Side::Buy, price, half_stopped(9900, 9200), &env(2))
        }),
        ("a named buy", |account| {
            let intent = OrderIntent::market(Side::Buy, Decimal::TWO);
            let intent = intent.with_bracket(half_stopped(9900, 9200));
            account.try_place_intent(intent).is_ok()
        }),
        ("a resting buy", |account| {
            let (price, ladder) = (Decimal::from(9300), half_stopped(9900, 9200));
            let shown = account.entry_as_sent(Side::Buy, price, ladder, &env(2));
            let went = account.place_resting(Side::Buy, EntryKind::Limit, price, ladder, &env(2));
            let rests = account.working_orders()[0].clone();
            assert_eq!(shown, Some((rests.quantity, rests.bracket)), "as shown");
            went
        }),
        ("a strategy's buy", |account| {
            let events = account.apply_strategy_command(Command::PlaceMarket {
                side: Side::Buy,
                quantity: Decimal::TWO,
                bracket: half_stopped(9900, 9200),
            });
            !matches!(events.as_slice(), [VenueEvent::Rejected(_)])
        }),
    ];
    for (name, door) in doors {
        let dir = ScratchDir::new("account-lock-trim-ladder");
        let (mut account, _lock) = account_at_10000(&dir, budget_rules(LockMode::Refuse));
        lose(&mut account, 600);
        account.record_lock_questions(true);
        assert!(door(&mut account), "{name} goes");
        let toast = account.take_toast().unwrap_or_default();
        assert!(
            toast.starts_with("SIM: trimmed to 1 by the lock"),
            "{toast}"
        );
        let asked = account.take_lock_questions().0.remove(0);
        let stops: Vec<_> = asked.bracket.parts().map(|part| part.stop_loss).collect();
        assert_eq!(
            stops,
            [Some(Decimal::from(9200))],
            "{name}: as a script reads it"
        );
        account.on_trade(&print(4, 9300));
        account.on_trade(&print(5, 9290));
        assert_eq!(held(&account), Decimal::ONE, "{name}");
        account.on_trade(&print(6, 9190));
        assert_eq!(held(&account), Decimal::ZERO, "{name} is stopped out");
    }
}

#[test]
fn a_reversal_at_an_open_loss_closes_whole_and_opens_what_is_left() {
    let dir = ScratchDir::new("account-lock-reverse");
    let (mut account, _lock) = account_at_10000(&dir, budget_rules(LockMode::Refuse));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(2)));
    account.on_trade(&print(2, 10_000));
    account.on_trade(&print(3, 9700));
    assert_eq!(held(&account), Decimal::TWO, "long 2, 600 down");
    let events = account
        .try_reverse_position(half_stopped(9000, 9900))
        .expect("a reversal is trimmed, never refused");
    assert!(!events.is_empty());
    assert!(
        (account.take_toast().unwrap_or_default()).starts_with("SIM: trimmed to 1 by the lock"),
    );
    account.on_trade(&print(4, 9700));
    let open = account.position_summary().expect("reversed");
    assert_eq!((open.side, open.quantity), (Side::Sell, Decimal::ONE));
    account.on_trade(&print(5, 9900));
    assert_eq!(held(&account), Decimal::ZERO, "under the stop it kept");
}

#[test]
fn an_open_loss_past_the_overshoot_flattens_once_and_locks() {
    let dir = ScratchDir::new("account-lock-auto-flatten");
    let mut rules = budget_rules(LockMode::Refuse);
    rules.max_size.enabled = false;
    let (mut account, lock) = account_at_10000(&dir, rules);
    lose(&mut account, 400);
    assert!(account.market(Side::Buy, Decimal::from(9600), Bracket::none(), &env(1)));
    account.on_trade(&print(4, 10_000));
    let rest = Decimal::from(9000);
    assert!(account.place_resting(Side::Buy, EntryKind::Limit, rest, Bracket::none(), &env(1)));
    account.on_trade(&print(5, 9301));
    assert_eq!(account.venue().in_flight(), 0, "-1099: nothing yet");
    account.on_trade(&print(6, 9300));
    assert!(
        account.working_orders().is_empty(),
        "the working entry is cancelled"
    );
    assert_eq!(account.venue().in_flight(), 1, "one close queued");
    assert!(lock.report().routes[0].auto_flattened.is_some());
    for (id, price) in [(7, 9200), (8, 9100), (9, 9000), (10, 8900)] {
        account.on_trade(&print(id, price));
    }
    assert!(account.position_summary().is_none(), "flat");
    assert_eq!(
        account.session_trades().len(),
        2,
        "the loss and one flatten"
    );
    assert_eq!(account.venue().in_flight(), 0, "nothing more was sent");
    let Answer::Refuse(refusal) = account.lock_standing() else {
        panic!("the day is locked");
    };
    assert_eq!(refusal.rule.id, LockRule::AutoFlatten.id());
}

#[test]
fn a_broker_route_sends_exactly_one_flatten() {
    let dir = ScratchDir::new("account-lock-broker-flatten");
    let (mut account, lock) = account_under(&dir, budget_rules(LockMode::Refuse));
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    account.on_trade(&print(3, 8950));
    assert_eq!(script.borrow().flattens, 0, "-1050 is inside the overshoot");
    script.borrow_mut().link = Some(quantick_trading::LinkState::Lost);
    account.on_trade(&print(4, 8900));
    assert_eq!(script.borrow().flattens, 0, "-1100 waits for the link");
    let waits = account.take_lock_close().expect("said while it waits");
    for part in ["nothing was sent", "may not work", "close it by hand"] {
        assert!(waits.message.contains(part), "{waits:?}");
    }
    account.on_trade(&print(4, 8900));
    assert_eq!(account.take_lock_close(), None, "said once");
    script.borrow_mut().link = None;
    let _ = account.poll_broker(0);
    assert_eq!(script.borrow().flattens, 1, "sent once the link is up");
    let sent = account.take_lock_close().expect("the popup is updated");
    assert_eq!(sent.title, "DEMO: the lock tried to close LOCKX");
    assert!(!waits.update && sent.update, "one popup, its text changed");
    let toast = account.take_toast().unwrap_or_default();
    assert!(
        toast.contains("if the broker refuses it, close the position by hand"),
        "{toast}"
    );
    for now_ms in 0..3 {
        let _ = account.poll_broker(now_ms);
    }
    for (id, price) in [(5, 8850), (6, 8800), (7, 8700)] {
        account.on_trade(&print(id, price));
    }
    assert!(account.position_summary().is_none(), "flat at the broker");
    let _ = account.poll_broker(3);
    let _ = account.poll_broker(4);
    let closed = account.take_lock_close().expect("it no longer says open");
    assert_eq!(closed.title, "DEMO: LOCKX is closed");
    assert!(closed.update, "never a second popup");
    assert_eq!(
        script.borrow().flattens,
        1,
        "in flight and after, never a second"
    );
    let report = lock.report();
    assert!(report.routes[1].auto_flattened.is_some(), "DEMO fired");
    assert!(report.routes[0].auto_flattened.is_none(), "SIM did not");
}

#[test]
fn a_refused_close_says_it_is_not_sent_again() {
    let dir = ScratchDir::new("account-lock-refused-close");
    let (mut account, _lock) = account_under(&dir, budget_rules(LockMode::Refuse));
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    let refused = |request| {
        VenueEvent::Rejected(RejectReason::Venue {
            code: None,
            message: quantick_trading::VenueText::new("expired"),
            request: Some(request),
        })
    };
    let said = |account: &mut PaperAccount, request| {
        script.borrow_mut().said.push(refused(request));
        let _ = account.poll_broker(0);
        account.take_toast().unwrap_or_default()
    };
    let not_resent =
        "this close is not sent again: if the position is still open, close it by hand";
    let flat = said(&mut account, quantick_trading::VenueRequest::Close);
    assert!(!flat.contains(not_resent), "nothing is held: {flat}");

    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    let held = said(&mut account, quantick_trading::VenueRequest::Close);
    assert_eq!(
        held,
        format!("DEMO: the broker bridge refused: expired - {not_resent}")
    );
    let stops = said(&mut account, quantick_trading::VenueRequest::Stops);
    assert!(!stops.contains(not_resent), "not a close: {stops}");

    script.borrow_mut().said.push(close_unclear());
    let _ = account.poll_broker(0);
    let unclear = "DEMO: no answer: the close may have gone through, check the terminal";
    assert_eq!(
        account.take_toast(),
        Some(format!("{unclear} - {not_resent}"))
    );
}

/// A close the broker's answer says nothing sure about.
fn close_unclear() -> VenueEvent {
    VenueEvent::Rejected(RejectReason::Unclear {
        code: Some(10_012),
        message: quantick_trading::VenueText::new("Request timed out"),
        request: quantick_trading::VenueRequest::Close,
    })
}

/// The lock's popup gives the reason in the same words as the toast.
#[test]
fn a_lock_close_with_no_clear_answer_or_never_sent_is_explained_in_its_popup() {
    let request = quantick_trading::VenueRequest::Close;
    let notice = VenueEvent::Notice;
    for (said, why) in [
        (close_unclear(), request.unclear()),
        (
            notice(quantick_trading::VenueNotice::OutcomeUnknown { request, id: None }),
            request.unclear(),
        ),
        (
            notice(quantick_trading::VenueNotice::NotSent { request }),
            request.not_sent(),
        ),
        (
            notice(quantick_trading::VenueNotice::ExitDropped),
            "was NOT sent",
        ),
    ] {
        let dir = ScratchDir::new("account-lock-close-unclear");
        let (mut account, _lock, script) = long_on_demo(&dir);
        script.borrow_mut().loses_flattens = true;
        account.on_trade(&print(3, 8900));
        script.borrow_mut().said.push(said);
        let popup = (1..5).find_map(|at| frame(&mut account, at * 100));
        let popup = popup.expect("raised");
        assert_eq!(popup.title, "DEMO: LOCKX is still open");
        assert!(popup.message.contains(why), "{}", popup.message);
    }
}

/// The broker's refusal of a close, whoever sent it.
fn close_refused() -> VenueEvent {
    VenueEvent::Rejected(RejectReason::Venue {
        code: Some(10_018),
        message: quantick_trading::VenueText::new("Market closed"),
        request: Some(quantick_trading::VenueRequest::Close),
    })
}

type Held = (
    PaperAccount,
    LockHandle,
    std::rc::Rc<std::cell::RefCell<crate::fake_broker::Script>>,
);

/// Long 1 on DEMO at 10000 under the lock.
fn long_on_demo(dir: &ScratchDir) -> Held {
    long_on(dir, TradeMode::Demo)
}

fn long_on(dir: &ScratchDir, mode: TradeMode) -> Held {
    let (mut account, lock) = account_under(dir, budget_rules(LockMode::Refuse));
    let (venue, script) = crate::fake_broker::broker(mode);
    account.attach_broker(venue);
    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    (account, lock, script)
}

/// One frame at `now_ms`: what the lock's popup shows after it, if new.
fn frame(account: &mut PaperAccount, now_ms: i64) -> Option<LockCloseNotice> {
    let _ = account.poll_broker(now_ms);
    account.take_lock_close()
}

#[test]
fn a_lock_close_the_broker_refuses_raises_its_notice_once() {
    let dir = ScratchDir::new("account-lock-close-notice");
    let (mut account, _lock, script) = long_on_demo(&dir);
    script.borrow_mut().loses_flattens = true;
    script.borrow_mut().said.push(close_refused());
    assert_eq!(frame(&mut account, 0), None, "the trader's own close");

    account.on_trade(&print(3, 8900));
    assert_eq!(script.borrow().flattens, 1, "the lock sent its close");
    script.borrow_mut().said.push(close_refused());
    script.borrow_mut().silent = true;
    assert_eq!(frame(&mut account, 100), None);
    assert_eq!(frame(&mut account, 200), None, "no state read since");
    script.borrow_mut().silent = false;
    let notice = frame(&mut account, 300).expect("raised");
    assert_eq!(notice.title, "DEMO: LOCKX is still open");
    assert!(!notice.update);
    for part in ["LOCKX", "Market closed", "close it by hand"] {
        assert!(notice.message.contains(part), "{}", notice.message);
    }
    for now_ms in (400..30_000).step_by(100) {
        assert_eq!(frame(&mut account, now_ms), None, "once");
    }
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

/// The lock's close is refused while the trader's close of a part is on its
/// way: the part fills, the rest stays open and nothing else will say so.
#[test]
fn a_refusal_heard_while_a_part_closes_is_raised_once_the_rest_stays_open() {
    let dir = ScratchDir::new("account-lock-close-part");
    let (mut account, lock) = account_under(&dir, budget_rules(LockMode::Refuse));
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(2)));
    account.on_trade(&print(2, 10_000));
    script.borrow_mut().loses_flattens = true;
    account.on_trade(&print(3, 9_400));
    assert_eq!(script.borrow().flattens, 1, "2 contracts, 1200 down");
    let events = account.dispatch(Command::ClosePartial {
        quantity: Decimal::ONE,
    });
    account.handle_events(events);
    script.borrow_mut().said.push(close_refused());
    for now_ms in [0, 100, 200] {
        assert_eq!(frame(&mut account, now_ms), None, "the part is on its way");
    }
    assert!(lock.followed_close(Route::Demo).is_some(), "still followed");
    account.on_trade(&print(4, 9_400));
    assert_eq!(held(&account), Decimal::ONE);
    let said: Vec<_> = (3..20)
        .filter_map(|tick| frame(&mut account, tick * 100))
        .collect();
    let [notice] = said.as_slice() else {
        panic!("exactly one popup: {said:?}");
    };
    assert_eq!(notice.title, "DEMO: LOCKX is still open");
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

#[test]
fn a_lock_close_that_simply_fills_shows_nothing_however_slow_up_to_the_wait() {
    let dir = ScratchDir::new("account-lock-close-slow");
    let (mut account, lock, _script) = long_on_demo(&dir);
    account.on_trade(&print(3, 8900));
    for now_ms in (0..RESULT_WAIT_MS).step_by(100) {
        assert_eq!(frame(&mut account, now_ms), None, "at {now_ms}");
    }
    account.on_trade(&print(4, 8900));
    assert!(account.position_summary().is_none(), "filled");
    for now_ms in [RESULT_WAIT_MS, RESULT_WAIT_MS + 100, RESULT_WAIT_MS + 200] {
        assert_eq!(frame(&mut account, now_ms), None);
    }
    assert_eq!(lock.followed_close(Route::Demo), None, "seen through");
}

#[test]
fn a_lock_close_without_a_result_is_said_after_the_wait_and_a_jump_is_no_wait() {
    let dir = ScratchDir::new("account-lock-close-overdue");
    let (mut account, _lock, script) = long_on_demo(&dir);
    account.on_trade(&print(3, 8900));
    assert_eq!(frame(&mut account, 1_000), None);
    let restored = 21 * 60_000;
    assert_eq!(frame(&mut account, restored), None, "a stall is one step");
    let waited = LONGEST_STEP_MS;
    for past in (100..RESULT_WAIT_MS - waited).step_by(100) {
        assert_eq!(frame(&mut account, restored + past), None, "at {past}");
    }
    let notice = frame(&mut account, restored + RESULT_WAIT_MS - waited).expect("overdue");
    assert_eq!(notice.title, "DEMO: close of LOCKX not confirmed");
    assert_eq!(frame(&mut account, restored + RESULT_WAIT_MS), None, "once");

    account.on_trade(&print(4, 8900));
    let at = restored + RESULT_WAIT_MS + 100;
    let said: Vec<_> = (0..5)
        .filter_map(|tick| frame(&mut account, at + tick * 100))
        .collect();
    let [closed] = said.as_slice() else {
        panic!("one update: {said:?}");
    };
    assert_eq!(closed.title, "DEMO: LOCKX is closed");
    assert!(closed.update, "never a second popup");
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

/// A terminal that closes keeps the bridge's link up and lists nothing: that
/// is no closed position, whether the failure was said before or not. On REAL,
/// the route a missing account counts as.
#[test]
fn a_terminal_that_logs_out_never_reads_as_a_closed_position() {
    for said_before in [false, true] {
        let dir = ScratchDir::new("account-lock-close-logged-out");
        let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
        script.borrow_mut().loses_flattens = true;
        account.on_trade(&print(3, 8900));
        if said_before {
            let _ = frame(&mut account, 0);
            let open = frame(&mut account, 100).expect("still open");
            assert_eq!(open.title, "REAL: LOCKX is still open");
        }
        script.borrow_mut().logged_out = true;
        let said: Vec<_> = (2..200)
            .filter_map(|tick| frame(&mut account, tick * 100))
            .map(|notice| notice.title)
            .collect();
        let unknown: &[&str] = if said_before {
            &[]
        } else {
            &["REAL: close of LOCKX not confirmed"]
        };
        assert_eq!(said, unknown, "no account is no closed position");
        script.borrow_mut().logged_out = false;
        let after: Vec<_> = (200..210)
            .filter_map(|tick| frame(&mut account, tick * 100))
            .map(|notice| notice.title)
            .collect();
        let expected: &[&str] = if said_before {
            &[]
        } else {
            &["REAL: LOCKX is still open"]
        };
        assert_eq!(after, expected, "the failure is said once");
        assert!(lock.followed_close(Route::Real).is_some());
        assert_eq!(script.borrow().flattens, 1, "it sends nothing");
    }
}

/// A position kept on screen while its account cannot be read counts for no
/// rule: the lock judges it, and closes once, when it was read again.
#[test]
fn the_lock_does_not_count_a_position_that_cannot_be_read() {
    let dir = ScratchDir::new("account-lock-unreadable");
    let (mut account, lock, script) = long_on_demo(&dir);
    let _ = frame(&mut account, 0);
    script.borrow_mut().logged_out = true;
    script.borrow_mut().remembers = true;
    let _ = frame(&mut account, 100);
    account.on_trade(&print(3, 8900));
    assert_eq!(account.route_kind(), Route::Demo);
    assert_eq!(account.open_points(), Some(Decimal::ZERO));
    let due = |lock: &LockHandle| lock.flatten_due(Route::Demo).is_some();
    assert!(!due(&lock));
    script.borrow_mut().logged_out = false;
    for (unread, sent) in [(true, 0), (false, 1)] {
        script.borrow_mut().unread = unread;
        for tick in 2..5 {
            let _ = frame(&mut account, tick * 100);
        }
        assert_eq!(script.borrow().flattens, sent, "not read yet: {unread}");
        assert_eq!(due(&lock), !unread);
    }
}

#[test]
fn a_close_with_no_state_after_it_is_said_too() {
    let dir = ScratchDir::new("account-lock-close-no-state");
    let (mut account, _lock, script) = long_on_demo(&dir);
    script.borrow_mut().loses_flattens = true;
    script.borrow_mut().silent = true;
    account.on_trade(&print(3, 8900));
    let said: Vec<_> = (0..400)
        .filter_map(|tick| frame(&mut account, tick * 100))
        .collect();
    let [unknown] = said.as_slice() else {
        panic!("one popup: {said:?}");
    };
    assert_eq!(unknown.title, "DEMO: close of LOCKX not confirmed");
}

#[test]
fn a_changed_broker_account_is_said_once_and_ends_the_following() {
    let dir = ScratchDir::new("account-lock-close-account");
    let (mut account, lock, script) = long_on_demo(&dir);
    account.on_trade(&print(3, 8900));
    let changed = VenueEvent::Notice(quantick_trading::VenueNotice::AccountChanged);
    script.borrow_mut().said.push(changed);
    let notice = frame(&mut account, 0).expect("said");
    assert_eq!(notice.title, "DEMO: close of LOCKX no longer followed");
    assert!(notice.message.contains("the broker account changed"));
    assert_eq!(lock.followed_close(Route::Demo), None);
    for now_ms in (100..30_000).step_by(100) {
        assert_eq!(frame(&mut account, now_ms), None, "once");
    }
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

/// The refusal comes while the venue is at another symbol: the wait says that
/// the result is unknown, and the check on the way back says the rest.
#[test]
fn a_lock_close_refused_while_another_symbol_is_watched_is_said_by_its_own_name() {
    let dir = ScratchDir::new("account-lock-close-other-symbol");
    let (mut first, lock, script) = long_on_demo(&dir);
    let mut second = PaperAccount::with_trades_dir(dir.path().join("second"));
    second.set_symbol("OTHER");
    second.set_trading_lock(lock.clone());
    script.borrow_mut().loses_flattens = true;
    first.on_trade(&print(3, 8900));
    assert_eq!(frame(&mut first, 0), None);

    // The double keeps its position, so OTHER shows one of its own.
    second.attach_broker(first.detach_broker().expect("attached"));
    script.borrow_mut().said.push(close_refused());
    let said: Vec<_> = (0..200)
        .filter_map(|tick| frame(&mut second, tick * 100))
        .collect();
    let [unknown] = said.as_slice() else {
        panic!("one popup while away: {said:?}");
    };
    assert_eq!(unknown.title, "DEMO: close of LOCKX not confirmed");

    first.attach_broker(second.detach_broker().expect("attached"));
    let said: Vec<_> = (200..400)
        .filter_map(|tick| frame(&mut first, tick * 100))
        .collect();
    let [open] = said.as_slice() else {
        panic!("one popup on the way back: {said:?}");
    };
    assert_eq!(open.title, "DEMO: LOCKX is still open");
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

#[test]
fn a_seat_is_kept_while_the_same_lock_is_handed_again() {
    let dir = ScratchDir::new("account-lock-seat");
    let (mut account, lock) = account_at_10000(&dir, budget_rules(LockMode::Refuse));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    account.on_trade(&print(3, 9900));
    account.set_trading_lock(lock.clone());
    assert_eq!(
        lock.report().routes[0].open_points,
        "-100",
        "one seat, told once"
    );
    drop(account);
    assert_eq!(
        lock.report().routes[0].open_points,
        "0",
        "it left with the account"
    );
}

#[test]
fn a_broker_venue_handed_to_another_tab_is_counted_once_and_flattened_once() {
    let dir = ScratchDir::new("account-lock-venue-moves");
    let (mut first, lock) = account_under(&dir, budget_rules(LockMode::Refuse));
    let mut second = PaperAccount::with_trades_dir(dir.path().join("second"));
    second.set_symbol("LOCKX");
    second.set_trading_lock(lock.clone());
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    first.attach_broker(venue);
    first.seed(&print(1, 10_000));
    assert!(first.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(2)));
    first.on_trade(&print(2, 10_000));
    first.on_trade(&print(3, 9700));
    // The trader switches tabs: the venue moves with its long 2, 600 down.
    second.attach_broker(first.detach_broker().expect("attached"));
    second.on_trade(&print(4, 9700));
    first.on_trade(&print(4, 9700));
    let demo = &lock.report().routes[1];
    assert_eq!(demo.open_points, "-600", "one venue, counted once");
    assert!(demo.auto_flattened.is_none(), "-600 is no breach");

    second.on_trade(&print(5, 9450));
    assert_eq!(script.borrow().flattens, 1, "-1100 flattens");
    // Back before the close fills: the venue's flatten is in flight.
    first.attach_broker(second.detach_broker().expect("attached"));
    for (id, price) in [(6, 9400), (7, 9300)] {
        first.on_trade(&print(id, price));
        second.on_trade(&print(id, price));
    }
    assert!(first.position_summary().is_none(), "flat at the broker");
    assert_eq!(
        script.borrow().flattens,
        1,
        "never a second, whichever tab holds it"
    );
}

#[test]
fn an_edit_waits_while_the_account_holds_a_position_or_cannot_say() {
    let dir = ScratchDir::new("account-lock-edit-holding");
    let (mut account, lock) = account_at_10000(&dir, LockRules::default());
    let standard = crate::trading_lock::Preset::Standard.rules(LockMode::Refuse);
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    lock.set_rules(standard.clone()).expect("valid rules");
    assert_eq!(lock.report().rules, LockRules::default(), "held: waits");

    let (mut flat, quiet) = account_at_10000(&dir, LockRules::default());
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    flat.attach_broker(venue);
    script.borrow_mut().link = Some(quantick_trading::LinkState::Lost);
    flat.on_trade(&print(2, 10_000));
    quiet.set_rules(standard.clone()).expect("valid rules");
    assert_eq!(quiet.report().rules, LockRules::default(), "no link: waits");
    script.borrow_mut().link = None;
    flat.on_trade(&print(3, 10_000));
    quiet.tell(
        1,
        CivilDate::from_ymd(2026, 12, 3),
        crate::trading_lock::ClockTime::hm(9, 0),
    );
    assert_eq!(quiet.report().rules, standard, "known flat: today");
}

#[path = "lock_due_account_tests.rs"]
mod lock_due_account_tests;

#[path = "other_account_tests.rs"]
mod other_account_tests;

#[path = "position_unknown_tests.rs"]
mod position_unknown_tests;

#[path = "lock_question_tests.rs"]
mod lock_question_tests;
