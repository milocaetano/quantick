// An exit refused because another account is logged in stays in front of the
// trader; an entry is a toast.

use quantick_trading::{VenueNotice, VenueRequest};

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

/// The lock's own close, refused so: said at once, and why when it is judged.
#[test]
fn the_locks_close_keeps_why_it_was_not_sent() {
    let dir = ScratchDir::new("account-lock-close-not-sent");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    account.on_trade(&print(3, 8_900));
    assert_eq!(script.borrow().flattens, 1);
    script.borrow_mut().said = vec![not_sent(VenueRequest::Close, true)];
    let popup = frame(&mut account, 0).expect("at once");
    assert!(popup.message.contains("7 at OTHER-1"), "{popup:?}");
    let judged = (1..4).find_map(|at| frame(&mut account, at * 100));
    let judged = judged.expect("still open");
    assert!(judged.message.contains("still open"), "{judged:?}");
    assert!(judged.message.contains("7 at OTHER-1"), "{judged:?}");
    assert_eq!(script.borrow().flattens, 1, "never resent");
}
