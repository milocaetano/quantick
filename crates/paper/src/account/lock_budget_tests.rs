// The account's doors under what is left of the day (1000 / 250 / 100,
// max 2): an entry over the size allowed goes trimmed at every door, a
// reversal keeps its close whole, and an open loss 100 past the limit
// flattens the account once — on SIM and through a broker route alike.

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

#[test]
fn a_reversal_at_an_open_loss_closes_whole_and_opens_what_is_left() {
    let dir = ScratchDir::new("account-lock-reverse");
    let (mut account, _lock) = account_at_10000(&dir, budget_rules(LockMode::Refuse));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(2)));
    account.on_trade(&print(2, 10_000));
    account.on_trade(&print(3, 9700));
    assert_eq!(held(&account), Decimal::TWO, "long 2, 600 down");
    let events = account
        .try_reverse_position(Bracket::none())
        .expect("a reversal is trimmed, never refused");
    assert!(!events.is_empty());
    assert!(
        (account.take_toast().unwrap_or_default()).starts_with("SIM: trimmed to 1 by the lock"),
    );
    account.on_trade(&print(4, 9700));
    let open = account.position_summary().expect("reversed");
    assert_eq!((open.side, open.quantity), (Side::Sell, Decimal::ONE));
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
    let Verdict::Refuse(refusal) = account.lock_standing() else {
        panic!("the day is locked");
    };
    assert_eq!(refusal.rule, LockRule::AutoFlatten);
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
    assert!(waits.message.contains("nothing was sent"), "{waits:?}");
    account.on_trade(&print(4, 8900));
    assert_eq!(account.take_lock_close(), None, "said once");
    script.borrow_mut().link = None;
    let _ = account.poll_broker(0);
    assert_eq!(script.borrow().flattens, 1, "sent once the link is up");
    let sent = account.take_lock_close().expect("the popup is updated");
    assert_eq!(sent.title, "DEMO: the lock sent its close of LOCKX");
    assert!(!waits.update && sent.update, "one popup, its text changed");
    let toast = account.take_toast().unwrap_or_default();
    assert!(
        toast.contains("if it refuses, close the position by hand"),
        "{toast}"
    );
    for now_ms in 0..3 {
        let _ = account.poll_broker(now_ms);
    }
    for (id, price) in [(5, 8850), (6, 8800), (7, 8700)] {
        account.on_trade(&print(id, price));
    }
    assert!(account.position_summary().is_none(), "flat at the broker");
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
}

/// The broker's refusal of a close, whoever sent it.
fn close_refused() -> VenueEvent {
    VenueEvent::Rejected(RejectReason::Venue {
        code: Some(10_018),
        message: quantick_trading::VenueText::new("Market closed"),
        request: Some(quantick_trading::VenueRequest::Close),
    })
}

/// The lock's close of LOCKX, sent and not answered.
fn on_its_way() -> crate::trading_lock::FollowedClose {
    crate::trading_lock::FollowedClose {
        symbol: "LOCKX".to_owned(),
        on_its_way: true,
        said: false,
    }
}

/// Long 1 on DEMO at 10000 under the lock.
fn long_on_demo(
    dir: &ScratchDir,
) -> (
    PaperAccount,
    LockHandle,
    std::rc::Rc<std::cell::RefCell<crate::fake_broker::Script>>,
) {
    let (mut account, lock) = account_under(dir, budget_rules(LockMode::Refuse));
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    (account, lock, script)
}

#[test]
fn a_lock_close_the_broker_refuses_raises_its_notice_once() {
    let dir = ScratchDir::new("account-lock-close-notice");
    let (mut account, _lock, script) = long_on_demo(&dir);
    script.borrow_mut().loses_flattens = true;
    let hear = |account: &mut PaperAccount, event| {
        script.borrow_mut().said.push(event);
        let _ = account.poll_broker(0);
        account.take_lock_close()
    };
    assert_eq!(
        hear(&mut account, close_refused()),
        None,
        "the trader's own"
    );

    account.on_trade(&print(3, 8900));
    assert_eq!(script.borrow().flattens, 1, "the lock sent its close");
    assert_eq!(account.take_lock_close(), None, "on its way: no popup");
    let notice = hear(&mut account, close_refused()).expect("raised");
    assert_eq!(notice.title, "DEMO: LOCKX may still be open");
    for part in ["LOCKX", "Market closed", "close it by hand"] {
        assert!(notice.message.contains(part), "{}", notice.message);
    }
    assert_eq!(hear(&mut account, close_refused()), None, "once");
    assert_eq!(script.borrow().flattens, 1, "it sends nothing");
}

#[test]
fn a_close_refused_while_the_locks_is_on_its_way_is_not_the_locks() {
    let dir = ScratchDir::new("account-lock-close-manual");
    let (mut account, lock, script) = long_on_demo(&dir);
    account.on_trade(&print(3, 8900));
    assert_eq!(account.closes_in_flight(), 1, "the lock's close");
    script.borrow_mut().said.push(close_refused());
    let _ = account.poll_broker(0);
    assert_eq!(account.take_lock_close(), None, "the lock's may still fill");
    let close = lock.followed_close(Route::Demo).expect("still followed");
    assert!(close.on_its_way && !close.said, "{close:?}");
    account.on_trade(&print(4, 8900));
    assert!(account.position_summary().is_none(), "filled");
    assert_eq!(lock.followed_close(Route::Demo), None, "seen through");
    assert_eq!(account.take_lock_close(), None);
}

#[test]
fn a_lost_answer_heard_on_another_symbol_names_the_locks_and_only_the_locks() {
    let dir = ScratchDir::new("account-lock-close-other-symbol");
    let (first, lock, _script) = long_on_demo(&dir);
    let mut second = PaperAccount::with_trades_dir(dir.path().join("second"));
    second.set_symbol("OTHER");
    second.set_trading_lock(lock.clone());
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    second.attach_broker(venue);
    let hear = |second: &mut PaperAccount, event| {
        script.borrow_mut().said.push(event);
        let _ = second.poll_broker(0);
        second.take_lock_close()
    };
    let unknown = || VenueEvent::Notice(quantick_trading::VenueNotice::OutcomeUnknown { id: None });
    lock.follow_close(Route::Demo, Some(on_its_way()));
    let lost = VenueEvent::Notice(quantick_trading::VenueNotice::LinkLost);
    assert_eq!(
        hear(&mut second, lost),
        None,
        "the link is not one symbol's"
    );
    let notice = hear(&mut second, unknown()).expect("nothing is held here: the lock's");
    assert_eq!(notice.title, "DEMO: LOCKX may still be open");

    second.seed(&print(1, 10_000));
    let buy = OrderIntent::market(Side::Buy, Decimal::ONE);
    assert!(second.try_place_intent(buy).is_ok());
    second.on_trade(&print(2, 10_000));
    assert!(second.position_summary().is_some());
    lock.follow_close(Route::Demo, Some(on_its_way()));
    assert_eq!(hear(&mut second, close_refused()), None, "its own close");
    assert_eq!(hear(&mut second, unknown()), None, "its own request");
    drop(first);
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
