// An exit refused because another account is logged in stays in front of the
// trader; an entry is a toast.

use quantick_trading::{LinkState, VenueNotice, VenueRequest};

use super::*;

fn not_sent(request: VenueRequest, exit: bool) -> VenueEvent {
    VenueEvent::Notice(VenueNotice::OtherAccount {
        request,
        made_for: Some("51234567 at XPMT5-PRD".into()),
        logged_in: Some("7 at OTHER-1".into()),
        exit,
    })
}

#[test]
fn an_exit_not_sent_stays_up_after_the_account_change_is_said() {
    for (request, what) in [
        (VenueRequest::Close, "the close never reached"),
        (VenueRequest::Cancel, "the cancel never reached"),
        (
            VenueRequest::Stops,
            "the stop and target change never reached",
        ),
        (VenueRequest::Modify, "the change never reached"),
        (VenueRequest::Submit, "the order never reached"),
    ] {
        let dir = ScratchDir::new("account-exit-not-sent");
        let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
        let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
        script.borrow_mut().said = vec![not_sent(request, true), changed];
        let popup = frame(&mut account, 0).expect("said in the popup");
        for part in [
            "nothing was sent",
            what,
            "51234567 at XPMT5-PRD",
            "7 at OTHER-1 is logged in",
            "is sent again",
            "A part of the exit may have gone out",
            "a stop order may already be cancelled: check the position's protection now",
            "press again",
        ] {
            assert!(popup.message.contains(part), "{part}: {popup:?}");
        }
        assert!(!popup.update, "raised, not an update");
        let toast = account.take_toast().expect("the last thing said");
        assert!(toast.contains("different account"), "{toast}");
        assert_eq!(frame(&mut account, 100), None, "once");
    }
}

/// The login change parks the venue; with nothing open there the simulator is
/// the account's route.
#[test]
fn an_exit_not_sent_from_a_parked_broker_is_said_too() {
    let cancel = VenueEvent::Notice(VenueNotice::CancelNotSent {
        order: "order #3 (buy 1 LOCKX @ 9000)".into(),
        made_for: "51234567 at XPMT5-PRD".into(),
    });
    for (said, part) in [
        (not_sent(VenueRequest::Stops, true), "7 at OTHER-1"),
        (cancel, "where the order may still be resting"),
    ] {
        for parked in [false, true] {
            let dir = ScratchDir::new("account-exit-not-sent-parked");
            let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
            if parked {
                account.park_broker();
                script.borrow_mut().flat = true;
                assert!(!account.broker_shown());
            }
            script.borrow_mut().said = vec![said.clone()];
            let popup = frame(&mut account, 0).expect("said in the popup");
            for part in [part, "never reached the broker", "51234567 at XPMT5-PRD"] {
                assert!(popup.message.contains(part), "{part}: {popup:?}");
            }
        }
    }
}

#[test]
fn an_entry_not_sent_is_a_toast_with_both_accounts() {
    let dir = ScratchDir::new("account-entry-not-sent");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().said = vec![not_sent(VenueRequest::Submit, false)];
    assert_eq!(frame(&mut account, 0), None);
    let toast = account.take_toast().expect("said");
    for part in ["never reached", "51234567 at XPMT5-PRD", "7 at OTHER-1"] {
        assert!(toast.contains(part), "{toast}");
    }
}

/// A flatten is a request per order and one for the close, and the lock may
/// speak in the same frame: a second popup would cover the first.
#[test]
fn everything_not_sent_in_one_frame_is_one_popup() {
    let dir = ScratchDir::new("account-exits-not-sent");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    let _ = account.take_toast();
    script.borrow_mut().said = vec![
        not_sent(VenueRequest::Cancel, true),
        not_sent(VenueRequest::Cancel, true),
        not_sent(VenueRequest::Close, true),
    ];
    account.outbox.lock_close = Some(LockCloseNotice {
        title: "REAL: the lock".into(),
        message: "What the lock said.".into(),
        update: false,
    });
    let popup = frame(&mut account, 0).expect("one popup");
    assert_eq!(popup.message.matches("the cancel never reached").count(), 1);
    for part in ["the close never reached", "What the lock said."] {
        assert!(popup.message.contains(part), "{popup:?}");
    }
    assert_eq!(account.take_lock_close(), None);
}

/// The lock sent its close, and the bridge refuses it over the account: as the
/// venue says it, the notice before the refusal.
fn refused_unread() -> Vec<VenueEvent> {
    let unread = VenueEvent::Notice(VenueNotice::OtherAccount {
        request: VenueRequest::Close,
        made_for: Some("51234567 at XPMT5-PRD".into()),
        logged_in: None,
        exit: true,
    });
    vec![unread, close_refused()]
}

fn lock_sent_its_close(dir: &ScratchDir) -> Held {
    let (mut account, lock, script) = long_on(dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    account.on_trade(&print(3, 8_900));
    assert_eq!(script.borrow().flattens, 1);
    assert_eq!(account.take_lock_close(), None, "nothing went wrong yet");
    (account, lock, script)
}

#[test]
fn the_locks_close_refused_over_the_account_goes_again_on_each_next_state() {
    for tries in [1, 5] {
        let dir = ScratchDir::new("account-lock-close-again");
        let (mut account, _lock, script) = lock_sent_its_close(&dir);
        for sent in 1..=tries {
            let at = i64::from(sent) * 1_000;
            script.borrow_mut().said = refused_unread();
            let popup = frame(&mut account, at).expect("said, or brought up to date");
            assert_eq!(popup.update, sent > 1, "opened once: {popup:?}");
            for part in ["tries to close LOCKX again", "51234567 at XPMT5-PRD"] {
                assert!(popup.message.contains(part), "{popup:?}");
            }
            let toast = account.take_toast().expect("the refusal");
            assert!(!toast.contains("not sent again"), "{toast}");
            script.borrow_mut().silent = true;
            for later in 1..4 {
                let _ = frame(&mut account, at + later * 100);
            }
            assert_eq!(script.borrow().flattens, sent, "no state was read since");
            {
                let mut script = script.borrow_mut();
                (script.silent, script.loses_flattens) = (false, sent < tries);
            }
            let _ = frame(&mut account, at + 500);
            assert_eq!(script.borrow().flattens, sent + 1, "with the next state");
        }
        account.on_trade(&print(4, 8_900));
        for at in 10..30 {
            let _ = frame(&mut account, at * 1_000);
        }
        assert!(account.is_flat(), "it filled");
        assert_eq!(script.borrow().flattens, tries + 1, "and no more");
    }
}

/// Another close of it may still fill, or the broker answered it: one refused
/// over the account then gives nothing back.
#[test]
fn the_locks_close_is_not_repeated_beside_one_unanswered_or_answered_otherwise() {
    for answered in [false, true] {
        let dir = ScratchDir::new("account-lock-close-beside");
        let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
        script.borrow_mut().loses_flattens = answered;
        account.on_trade(&print(3, 8_900));
        assert_eq!(account.closes_in_flight(), usize::from(!answered));
        let mut said = refused_unread();
        if answered {
            said.insert(0, close_refused());
        }
        script.borrow_mut().said = said;
        for at in 0..20 {
            let _ = frame(&mut account, at * 1_000);
        }
        assert_eq!(script.borrow().flattens, 1, "answered: {answered}");
    }
}

#[test]
fn the_locks_close_refused_over_the_account_goes_to_no_other_account() {
    for told in [false, true] {
        let dir = ScratchDir::new("account-lock-close-login");
        let (mut account, _lock, script) = lock_sent_its_close(&dir);
        let log_in = |login: u64| {
            let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
            let mut script = script.borrow_mut();
            script.login = Some(login);
            script.said.extend(told.then_some(changed));
        };
        script.borrow_mut().said = vec![not_sent(VenueRequest::Close, true), close_refused()];
        log_in(7);
        for at in 0..10 {
            let _ = frame(&mut account, at * 1_000);
        }
        assert_eq!(script.borrow().flattens, 1, "another account is in");
        log_in(51_234_567);
        for at in 10..20 {
            let _ = frame(&mut account, at * 1_000);
        }
        assert_eq!(script.borrow().flattens, 2, "once, back on its own");
    }
}

fn cancel_not_sent(order: u64) -> VenueEvent {
    VenueEvent::Notice(VenueNotice::CancelNotSent {
        order: format!("order #{order} (buy 1 LOCKX @ 9000)"),
        made_for: "51234567 at XPMT5-PRD".into(),
    })
}

/// The lock cancels an order first: refused, nothing of its flatten was sent.
#[test]
fn a_refused_cancel_of_the_locks_flatten_gives_it_back_too() {
    let dir = ScratchDir::new("account-lock-cancel-again");
    let (mut account, _lock, script) = lock_sent_its_close(&dir);
    script.borrow_mut().said = vec![cancel_not_sent(3), cancel_not_sent(3)];
    let popup = frame(&mut account, 0).expect("said");
    assert!(popup.message.contains("tries to close LOCKX again"));
    assert!(!popup.message.contains("press again"), "{popup:?}");
    let _ = frame(&mut account, 1_000);
    assert_eq!(script.borrow().flattens, 2);
}

/// The order may still rest: said in the popup whatever the close does, beside
/// one unanswered, one refused by the broker and one the lock has back.
#[test]
fn a_cancel_not_sent_always_reaches_the_popup_and_contradicts_nothing() {
    for case in ["unanswered", "refused", "due again"] {
        let dir = ScratchDir::new("account-lock-cancel-said");
        let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
        script.borrow_mut().loses_flattens = case != "unanswered";
        account.on_trade(&print(3, 8_900));
        let first = match case {
            "unanswered" => vec![],
            "refused" => vec![close_refused()],
            _ => refused_unread(),
        };
        script.borrow_mut().said = first;
        script.borrow_mut().silent = true;
        let _ = frame(&mut account, 0);
        for order in [3, 4] {
            script.borrow_mut().said = vec![cancel_not_sent(order)];
            let popup = frame(&mut account, 100).expect("said");
            assert_eq!(popup.title, EXIT_NOT_SENT, "kept beside the next one");
            assert!(!popup.update, "{case}: raised");
            let named = format!("order #{order} (buy 1");
            for part in [named.as_str(), "cancel it there if it still rests"] {
                assert!(popup.message.contains(part), "{case}, {part}: {popup:?}");
            }
            assert!(!popup.message.contains("is sent again"), "{popup:?}");
            script.borrow_mut().said = vec![cancel_not_sent(order)];
            assert_eq!(frame(&mut account, 200), None, "{case}: once");
        }
    }
}

/// The cancel's refusal comes one poll before the close's.
#[test]
fn a_cancel_refused_before_the_close_and_the_close_refused_say_the_same() {
    let dir = ScratchDir::new("account-lock-cancel-then-close");
    let (mut account, _lock, script) = lock_sent_its_close(&dir);
    script.borrow_mut().silent = true;
    script.borrow_mut().said = vec![cancel_not_sent(3)];
    let first = frame(&mut account, 0).expect("the cancel");
    script.borrow_mut().said = refused_unread();
    let second = frame(&mut account, 100);
    for popup in [Some(first), second].into_iter().flatten() {
        assert!(!popup.message.contains("press again"), "{popup:?}");
    }
    script.borrow_mut().silent = false;
    let _ = frame(&mut account, 1_000);
    assert_eq!(script.borrow().flattens, 2);
}

#[test]
fn a_position_closed_by_hand_before_the_second_try_leaves_nothing_due() {
    let dir = ScratchDir::new("account-lock-closed-by-hand");
    let (mut account, _lock, script) = lock_sent_its_close(&dir);
    script.borrow_mut().said = refused_unread();
    let popup = frame(&mut account, 0).expect("said");
    assert!(popup.message.contains("If Quantick is closed"), "{popup:?}");
    script.borrow_mut().flat = true;
    let said: Vec<_> = (1..15)
        .filter_map(|at| frame(&mut account, at * 1_000))
        .collect();
    let titles: Vec<_> = said.iter().map(|said| said.title.as_str()).collect();
    assert_eq!(
        titles,
        ["REAL: LOCKX is closed"],
        "the popup is brought up to date"
    );
    script.borrow_mut().flat = false;
    for at in 15..30 {
        assert_eq!(frame(&mut account, at * 1_000), None);
    }
    assert_eq!(script.borrow().flattens, 1, "a later position is not its");
}

/// A terminal that just logged in may list nothing yet: neither that nor one
/// seen before a break in what is read ends the close.
#[test]
fn a_position_that_shows_late_after_a_log_in_is_still_closed_once() {
    for breaks in ["none", "link", "login", "unread", "away"] {
        let dir = ScratchDir::new("account-lock-late-list");
        let (mut account, _lock, script) = lock_sent_its_close(&dir);
        script.borrow_mut().said = refused_unread();
        assert!(frame(&mut account, 0).is_some(), "said");
        script.borrow_mut().flat = true;
        let flat = |account: &mut PaperAccount, seconds: std::ops::Range<i64>| {
            for at in seconds {
                let said = frame(account, at * 1_000);
                assert_eq!(said, None, "{breaks}: not called closed");
            }
        };
        flat(&mut account, 1..10);
        if breaks != "none" {
            let broken = |on: bool| {
                let mut script = script.borrow_mut();
                match breaks {
                    "link" => script.link = on.then_some(LinkState::Lost),
                    "login" => script.login = Some(if on { 7 } else { 51_234_567 }),
                    _ => script.unread = on,
                }
            };
            if breaks == "away" {
                flat(&mut account, 15..24);
            } else {
                broken(true);
                flat(&mut account, 10..11);
                broken(false);
                flat(&mut account, 11..20);
            }
        }
        script.borrow_mut().flat = false;
        for later in 0..20 {
            let _ = frame(&mut account, 100_000 + later * 1_000);
        }
        assert_eq!(script.borrow().flattens, 2, "{breaks}: once");
    }
}

/// The sweep's close is on its way: one by hand beside it would turn the position.
#[test]
fn a_close_refused_beside_the_kill_switchs_own_never_says_to_close_by_hand() {
    let dir = ScratchDir::new("account-lock-kill-closes");
    let (mut account, _lock, script) = lock_sent_its_close(&dir);
    let _ = account.take_toast();
    script.borrow_mut().said = vec![VenueEvent::Rejected(RejectReason::KillCloses)];
    let said: Vec<_> = (0..4)
        .filter_map(|at| frame(&mut account, at * 1_000))
        .collect();
    let toast = account.take_toast().expect("said");
    let popup = said.first().expect("still open").message.clone();
    for text in [toast, popup] {
        assert!(text.contains("already closing this position"), "{text}");
        assert!(!text.contains("by hand"), "{text}");
    }
    assert_eq!(script.borrow().flattens, 1);
}

/// An order that still rests, or a state from before the refusal, ends nothing.
#[test]
fn a_close_stays_due_until_a_fresh_state_shows_nothing_open_or_working() {
    let dir = ScratchDir::new("account-lock-due-kept");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    account.on_trade(&print(3, 8_900));
    script.borrow_mut().said = refused_unread();
    script.borrow_mut().silent = true;
    script.borrow_mut().flat = true;
    for at in 0..5 {
        let _ = frame(&mut account, at * 1_000);
    }
    script.borrow_mut().flat = false;
    script.borrow_mut().silent = false;
    let _ = frame(&mut account, 6_000);
    assert_eq!(script.borrow().flattens, 2, "still due: nothing was read");
}
