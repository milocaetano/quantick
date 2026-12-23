// The lock's one flatten while the broker can take no close: it is neither
// claimed nor sent, the trader is told, and it goes out once when it can.
// Entries stay refused all along.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_trading::LinkState;

use super::super::auto_flatten::{BLOCK_WAIT_MS, LockCloseNotice};
use super::*;
use crate::fake_broker::Script;

const NO_STATE: &str = "no state yet";
const NOT_NETTING: &str = "this account hedges positions";

/// Long 1 on `mode` at 10000 with a daily limit of 1000 and the auto-flatten
/// 100 past it.
fn long(dir: &ScratchDir, mode: TradeMode) -> (PaperAccount, LockHandle, Rc<RefCell<Script>>) {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    let (mut account, lock) = account_under(dir, rules);
    let (venue, script) = crate::fake_broker::broker(mode);
    account.attach_broker(venue);
    account.seed(&print(1, 10_000));
    assert!(account.market(Side::Buy, Decimal::from(10_000), Bracket::none(), &env(1)));
    account.on_trade(&print(2, 10_000));
    assert!(account.position_summary().is_some(), "long");
    (account, lock, script)
}

/// The same, 1100 down with the link lost: the lock is due.
fn due_with_the_link_down(dir: &ScratchDir) -> (PaperAccount, LockHandle, Rc<RefCell<Script>>) {
    let (mut account, lock, script) = long(dir, TradeMode::Demo);
    drop_link(&script);
    account.on_trade(&print(3, 8_900));
    assert!(lock.flatten_unclaimed(account.lock_at()), "due and kept");
    (account, lock, script)
}

fn drop_link(script: &Rc<RefCell<Script>>) {
    let mut script = script.borrow_mut();
    script.link = Some(LinkState::Lost);
    script.write_block = Some(NO_STATE);
}

/// The link is up; no state was read over it yet.
fn restore_link(script: &Rc<RefCell<Script>>) {
    script.borrow_mut().link = None;
}

fn first_state(script: &Rc<RefCell<Script>>) {
    script.borrow_mut().write_block = None;
}

/// Five frames a tenth of a second apart from `from_ms`, entries refused in
/// each: the flattens sent so far, and what the popup was told.
fn frames(
    account: &mut PaperAccount,
    script: &Rc<RefCell<Script>>,
    from_ms: i64,
) -> (u32, Vec<LockCloseNotice>) {
    let mut said = Vec::new();
    for tick in 0..5 {
        let _ = account.poll_broker(from_ms + tick * 100);
        said.extend(account.take_lock_close());
        assert!(
            !account.market(Side::Buy, Decimal::from(8_900), Bracket::none(), &env(1)),
            "entries stay refused"
        );
    }
    (script.borrow().flattens, said)
}

#[test]
fn the_flatten_waits_for_the_first_state_and_goes_out_once() {
    let dir = ScratchDir::new("account-lock-reconnect");
    let (mut account, _lock, script) = due_with_the_link_down(&dir);
    let (sent, said) = frames(&mut account, &script, 0);
    assert_eq!((sent, said.len()), (0, 1), "said while the link is down");
    restore_link(&script);
    let (sent, said) = frames(&mut account, &script, 500);
    assert_eq!((sent, said.len()), (0, 0), "no state yet: kept");
    first_state(&script);
    let (sent, said) = frames(&mut account, &script, 1_000);
    assert_eq!(sent, 1, "one close");
    assert!(said.iter().all(|notice| notice.update), "{said:?}");
    account.on_trade(&print(4, 8_900));
    assert!(account.position_summary().is_none(), "filled");
    assert_eq!(frames(&mut account, &script, 1_500).0, 1, "and no other");
}

#[test]
fn nothing_is_sent_when_the_first_state_shows_no_position() {
    let dir = ScratchDir::new("account-lock-reconnect-flat");
    let (mut account, _lock, script) = due_with_the_link_down(&dir);
    restore_link(&script);
    script.borrow_mut().reads_flat = true;
    first_state(&script);
    assert_eq!(frames(&mut account, &script, 0).0, 0);
}

/// An empty list that is corrected a moment later only delays the flatten:
/// nothing is claimed while nothing is open. One read empty after it was
/// sent brings no second.
#[test]
fn a_state_that_wrongly_reads_flat_never_makes_two_flattens() {
    let dir = ScratchDir::new("account-lock-reconnect-corrected");
    let (mut account, lock, script) = due_with_the_link_down(&dir);
    script.borrow_mut().loses_flattens = true;
    restore_link(&script);
    script.borrow_mut().reads_flat = true;
    first_state(&script);
    assert_eq!(frames(&mut account, &script, 0).0, 0);
    assert!(lock.flatten_unclaimed(account.lock_at()), "kept");
    for (reads_flat, from_ms) in [(false, 500), (true, 1_000), (false, 1_500)] {
        script.borrow_mut().reads_flat = reads_flat;
        assert_eq!(frames(&mut account, &script, from_ms).0, 1);
    }
}

#[test]
fn a_link_that_keeps_dropping_gets_one_flatten_at_most() {
    let dir = ScratchDir::new("account-lock-reconnect-flapping");
    let (mut account, _lock, script) = due_with_the_link_down(&dir);
    script.borrow_mut().loses_flattens = true;
    for round in 0..3 {
        restore_link(&script);
        let sent = frames(&mut account, &script, round * 1_000).0;
        assert_eq!(sent, 0, "dropped before a state");
        drop_link(&script);
        assert_eq!(frames(&mut account, &script, round * 1_000 + 500).0, 0);
    }
    for round in 3..6 {
        restore_link(&script);
        first_state(&script);
        assert_eq!(frames(&mut account, &script, round * 1_000).0, 1);
        drop_link(&script);
        assert_eq!(frames(&mut account, &script, round * 1_000 + 500).0, 1);
    }
}

/// A block that never clears, over a link that is up, is said once with its
/// reason; one that clears within the wait is not said at all.
#[test]
fn a_venue_that_takes_no_close_is_said_once_after_a_short_wait() {
    for (block, clears) in [(NOT_NETTING, false), (NO_STATE, true)] {
        let dir = ScratchDir::new("account-lock-blocked");
        let (mut account, lock, script) = long(&dir, TradeMode::Demo);
        script.borrow_mut().write_block = Some(block);
        account.on_trade(&print(3, 8_900));
        let mut said = Vec::new();
        for now_ms in (0..BLOCK_WAIT_MS).step_by(100) {
            let _ = account.poll_broker(now_ms);
            said.extend(account.take_lock_close());
        }
        assert!(said.is_empty(), "within the wait: {said:?}");
        if clears {
            first_state(&script);
        }
        for tick in 0..50 {
            let _ = account.poll_broker(BLOCK_WAIT_MS + tick * 100);
            said.extend(account.take_lock_close());
        }
        if clears {
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(script.borrow().flattens, 1);
            continue;
        }
        let [notice] = said.as_slice() else {
            panic!("one popup: {said:?}");
        };
        assert_eq!(notice.title, "DEMO: nothing was sent to close LOCKX");
        assert!(notice.message.contains(NOT_NETTING), "{}", notice.message);
        assert_eq!(script.borrow().flattens, 0, "nothing was sent");
        assert!(lock.flatten_unclaimed(account.lock_at()), "kept");
    }
}

/// The lock is due while the venue is blocked, then the terminal logs out and
/// takes the position out of sight: said once. After the login one close goes
/// out if the position is open, none if it is gone, and the logout itself is
/// no close: nothing is journaled.
#[test]
fn a_logout_with_the_lock_due_is_said_once_and_the_login_brings_one_close() {
    for (mode, word) in [(TradeMode::Real, "REAL"), (TradeMode::Demo, "DEMO")] {
        for open_after in [true, false] {
            let dir = ScratchDir::new("account-lock-logged-out");
            let (mut account, lock, script) = long(&dir, mode);
            script.borrow_mut().write_block = Some(NO_STATE);
            account.on_trade(&print(3, 8_900));
            assert!(lock.flatten_unclaimed(account.lock_at()), "due and kept");
            script.borrow_mut().logged_out = true;
            let mut said = Vec::new();
            for tick in 0..100 {
                let _ = account.poll_broker(tick * 100);
                said.extend(account.take_lock_close());
            }
            let [notice] = said.as_slice() else {
                panic!("one popup: {said:?}");
            };
            assert_eq!(
                notice.title,
                format!("{word}: nothing was sent to close LOCKX")
            );
            assert!(notice.message.contains("the terminal is logged out"));
            assert_eq!(script.borrow().flattens, 0);
            assert!(account.session_trades().is_empty(), "a logout is no close");

            {
                let mut state = script.borrow_mut();
                state.logged_out = false;
                state.write_block = None;
                state.reads_flat = !open_after;
            }
            let (sent, said) = frames(&mut account, &script, 10_000);
            assert_eq!(sent, u32::from(open_after));
            assert!(said.iter().all(|notice| notice.update), "{said:?}");
            assert!(account.session_trades().is_empty(), "nothing filled yet");
        }
    }
}

/// The day passed its limit on closed trades and nothing was open: a logout
/// later has nothing to warn about.
#[test]
fn a_logout_after_a_flat_day_says_nothing() {
    let dir = ScratchDir::new("account-lock-logged-out-flat");
    let (mut account, lock, script) = long(&dir, TradeMode::Real);
    let _ = account.close_position();
    account.on_trade(&print(3, 8_900));
    assert!(account.position_summary().is_none(), "closed 1100 down");
    let _ = account.poll_broker(0);
    assert!(
        lock.flatten_unclaimed(account.lock_at()),
        "due, nothing open"
    );
    script.borrow_mut().logged_out = true;
    script.borrow_mut().write_block = Some(NO_STATE);
    for tick in 0..100 {
        let _ = account.poll_broker(tick * 100);
        assert_eq!(account.take_lock_close(), None);
    }
    assert_eq!(script.borrow().flattens, 0);
}

/// The venue goes to another chart before the wait is over: said at once by
/// the symbol left behind. Nothing is sent there; back on its own chart the
/// kept attempt goes out, once.
#[test]
fn a_chart_left_while_the_close_waits_is_said_and_closed_on_the_way_back() {
    let dir = ScratchDir::new("account-lock-left-chart");
    let (mut first, lock, script) = long(&dir, TradeMode::Demo);
    script.borrow_mut().write_block = Some(NO_STATE);
    first.on_trade(&print(3, 8_900));
    let _ = first.poll_broker(0);
    assert_eq!(first.take_lock_close(), None, "within the wait");
    let mut second = PaperAccount::with_trades_dir(dir.path().join("second"));
    second.set_symbol("OTHER");
    second.set_trading_lock(lock.clone());
    script.borrow_mut().reads_flat = true;
    second.attach_broker(first.detach_broker().expect("attached"));
    let mut said = Vec::new();
    for tick in 1..40 {
        let _ = second.poll_broker(tick * 100);
        said.extend(second.take_lock_close());
    }
    first_state(&script);
    for tick in 40..80 {
        let _ = second.poll_broker(tick * 100);
        said.extend(second.take_lock_close());
    }
    let [notice] = said.as_slice() else {
        panic!("one popup: {said:?}");
    };
    assert_eq!(notice.title, "DEMO: nothing was sent to close LOCKX");
    assert_eq!(script.borrow().flattens, 0, "OTHER is not closed for it");

    script.borrow_mut().reads_flat = false;
    first.attach_broker(second.detach_broker().expect("attached"));
    for tick in 80..90 {
        let _ = first.poll_broker(tick * 100);
    }
    assert_eq!(script.borrow().flattens, 1);
}
