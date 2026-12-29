// Independent cases: a lock's close kept while the terminal moves between
// accounts that differ by trade mode, login or server, and back.

use quantick_trading::{LinkState, VenueNotice};

use super::*;
use crate::fake_broker::Script;
use crate::trading_lock::store::{DAY_FILE, HostedLock};

const LOGIN: u64 = 51_234_567;
const SERVER: &str = "XPMT5-PRD";

type Name = (u64, &'static str, TradeMode);
type Shared = std::rc::Rc<std::cell::RefCell<Script>>;

/// Twenty seconds of frames and prints at `price`.
fn seconds(account: &mut PaperAccount, from: i64, price: i64) {
    for at in from..from + 20 {
        let _ = frame(account, at * 1_000);
        account.on_trade(&print(100 + u64::try_from(at).unwrap_or(0), price));
        let _ = account.take_lock_close();
    }
}

/// The terminal is on `name` from here, and says so as MetaTrader does.
fn moves(script: &Shared, name: Name, flat: bool) {
    let mut script = script.borrow_mut();
    (script.login, script.server, script.trade_mode) = (Some(name.0), Some(name.1), Some(name.2));
    (script.link, script.silent, script.flat) = (None, false, flat);
    let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
    script.said.push(changed);
}

fn buy_refused(account: &mut PaperAccount, script: &Shared) -> bool {
    let before = script.borrow().submits;
    let price = Decimal::from(10_000);
    let taken = account.market(Side::Buy, price, Bracket::none(), &env(1));
    !taken && script.borrow().submits == before
}

fn others(fired: TradeMode) -> Vec<Name> {
    let mut names = Vec::new();
    for login in [LOGIN, LOGIN + 1] {
        for server in [SERVER, "OTHER-1"] {
            for mode in [TradeMode::Demo, TradeMode::Contest, TradeMode::Real] {
                if (login, server, mode) != (LOGIN, SERVER, fired) {
                    names.push((login, server, mode));
                }
            }
        }
    }
    names
}

/// The lock fires with the link down, so its close waits.
#[test]
fn a_close_never_sent_waits_for_its_own_name() {
    let mut failed = Vec::new();
    for fired in [TradeMode::Demo, TradeMode::Contest, TradeMode::Real] {
        for other in others(fired) {
            for holds in [false, true] {
                let dir = ScratchDir::new("mode-independent-waits");
                let (mut account, lock, script) = long_on(&dir, fired);
                script.borrow_mut().link = Some(LinkState::Lost);
                script.borrow_mut().silent = true;
                seconds(&mut account, 1, 8_900);
                let case = format!("fired on {fired:?}, moved to {other:?}, holds {holds}");
                assert_eq!(lock.closes_kept(), 1, "{case}: it fired");
                assert_eq!(script.borrow().flattens, 0, "{case}");

                // The mark goes back to the entry first, so that no other
                // account's lock has a loss to fire on.
                seconds(&mut account, 21, 10_000);
                let submits = script.borrow().submits;
                moves(&script, other, !holds);
                seconds(&mut account, 30, 10_000);
                let (sent, kept) = (script.borrow().flattens, lock.closes_kept());
                if (sent, kept, script.borrow().submits) != (0, 1, submits) {
                    failed.push(format!("{case}: away sent {sent}, kept {kept}"));
                    continue;
                }

                moves(&script, (LOGIN, SERVER, fired), false);
                seconds(&mut account, 60, 10_000);
                let sent = script.borrow().flattens;
                let refused = buy_refused(&mut account, &script);
                if (sent, refused) != (1, true) {
                    failed.push(format!("{case}: back sent {sent}, refused {refused}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The close went out and nothing came of it.
#[test]
fn a_close_sent_and_lost_is_not_shown_done_by_another_name() {
    let mut failed = Vec::new();
    for fired in [TradeMode::Demo, TradeMode::Contest, TradeMode::Real] {
        for other in others(fired) {
            for holds in [false, true] {
                let dir = ScratchDir::new("mode-independent-lost");
                let (mut account, lock, script) = long_on(&dir, fired);
                script.borrow_mut().loses_flattens = true;
                seconds(&mut account, 1, 8_900);
                let case = format!("fired on {fired:?}, moved to {other:?}, holds {holds}");
                assert_eq!(script.borrow().flattens, 1, "{case}: it fired");

                // The mark goes back to the entry first, so that no other
                // account's lock has a loss to fire on.
                seconds(&mut account, 21, 10_000);
                moves(&script, other, !holds);
                seconds(&mut account, 30, 10_000);
                let (sent, kept) = (script.borrow().flattens, lock.closes_kept());
                if (sent, kept) != (1, 1) {
                    failed.push(format!("{case}: away sent {sent}, kept {kept}"));
                    continue;
                }

                moves(&script, (LOGIN, SERVER, fired), false);
                seconds(&mut account, 60, 10_000);
                let (sent, kept) = (script.borrow().flattens, lock.closes_kept());
                let refused = buy_refused(&mut account, &script);
                if (sent, kept, refused) != (1, 1, true) {
                    failed.push(format!(
                        "{case}: back sent {sent}, kept {kept}, refused {refused}"
                    ));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Restarted with the saved day while the terminal is on the real account.
#[test]
fn a_demo_lock_survives_a_restart_and_a_visit_to_real() {
    let dir = ScratchDir::new("mode-independent-restart");
    let [rules, day] = ["trading-lock.toml", DAY_FILE].map(|file| dir.path().join(file));
    let open = || {
        let hosted = HostedLock::open(rules.clone(), day.clone());
        let date = CivilDate::from_ymd(2026, 12, 3);
        hosted.handle.tell(0, date, ClockTime::hm(9, 0));
        hosted
    };
    let first = open();
    let set = first.handle.set_rules(budget_rules(LockMode::Refuse));
    set.expect("a quiet day");
    let (mut account, _, script) = long_on(&dir, TradeMode::Demo);
    account.set_trading_lock(first.handle.clone());
    script.borrow_mut().link = Some(LinkState::Lost);
    script.borrow_mut().silent = true;
    seconds(&mut account, 1, 8_900);
    first.save();
    drop(account);

    let again = open();
    let fresh = ScratchDir::new("mode-independent-restarted");
    let (mut account, _, script) = long_on(&fresh, TradeMode::Demo);
    account.set_trading_lock(again.handle.clone());
    moves(&script, (LOGIN, SERVER, TradeMode::Real), true);
    seconds(&mut account, 1, 10_000);
    assert_eq!(script.borrow().flattens, 0, "nothing to the real account");
    assert_eq!(again.handle.report().unconfirmed_closes.len(), 1);
    moves(&script, (LOGIN, SERVER, TradeMode::Demo), false);
    seconds(&mut account, 30, 10_000);
    assert_eq!(script.borrow().flattens, 0, "never sent by a later run");
    assert_eq!(again.handle.report().unconfirmed_closes.len(), 1);
    assert!(buy_refused(&mut account, &script), "demo stays locked");
}

/// A mode never read, then read: nothing may stay marked open for good. Read
/// from the start is the control.
#[test]
fn probe_a_mode_read_late_leaves_no_login_marked_open() {
    let mut stuck = Vec::new();
    for first in [TradeMode::Demo, TradeMode::Unknown] {
        let dir = ScratchDir::new("mode-independent-late");
        let (mut account, _lock, script) = long_on(&dir, first);
        seconds(&mut account, 1, 10_000);
        moves(&script, (LOGIN, SERVER, TradeMode::Demo), false);
        seconds(&mut account, 30, 10_000);
        script.borrow_mut().flat = true;
        seconds(&mut account, 60, 10_000);
        if account.broker_exposed() {
            stuck.push(first);
        }
    }
    assert!(stuck.is_empty(), "flat and read, yet still open: {stuck:?}");
}

/// The lock fires before any mode was read: the close is a real account's, so
/// it goes to no demo account and goes out once the account reads real.
#[test]
fn a_close_fired_before_any_mode_was_read_goes_to_real_alone() {
    let dir = ScratchDir::new("mode-independent-unread-fired");
    let (mut account, lock, script) = long_on(&dir, TradeMode::Unknown);
    script.borrow_mut().link = Some(LinkState::Lost);
    script.borrow_mut().silent = true;
    seconds(&mut account, 1, 8_900);
    seconds(&mut account, 21, 10_000);
    assert_eq!(lock.closes_kept(), 1, "it fired");
    for mode in [TradeMode::Demo, TradeMode::Contest] {
        moves(&script, (LOGIN, SERVER, mode), false);
        seconds(&mut account, 40, 10_000);
        assert_eq!(script.borrow().flattens, 0, "{mode:?}");
        assert_eq!(lock.closes_kept(), 1, "{mode:?}");
    }
    moves(&script, (LOGIN, SERVER, TradeMode::Real), false);
    seconds(&mut account, 80, 10_000);
    assert_eq!(script.borrow().flattens, 1);
}

/// A real account open, then its demo namesake read flat: still open.
#[test]
fn a_flat_demo_read_does_not_free_an_open_real_account() {
    let dir = ScratchDir::new("mode-independent-real-open");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    seconds(&mut account, 1, 10_000);
    moves(&script, (LOGIN, SERVER, TradeMode::Demo), true);
    seconds(&mut account, 30, 10_000);
    assert!(account.broker_exposed(), "the real account is still open");
}

/// The same with the mode not read yet when the position was noted: it may be
/// a real account's. `real` is the control.
#[test]
fn a_flat_demo_read_does_not_free_what_was_open_before_any_mode_was_read() {
    let mut freed = Vec::new();
    for first in [TradeMode::Real, TradeMode::Unknown] {
        let dir = ScratchDir::new("mode-independent-unread-open");
        let (mut account, _lock, script) = long_on(&dir, first);
        seconds(&mut account, 1, 10_000);
        moves(&script, (LOGIN, SERVER, TradeMode::Demo), true);
        seconds(&mut account, 30, 10_000);
        if !account.broker_exposed() {
            freed.push(first);
        }
    }
    assert!(freed.is_empty(), "freed by a flat demo read: {freed:?}");
}

/// Noted before any mode was read, then the first mode read shows the position
/// given: what a later flat read of each account leaves marked open.
#[test]
fn an_open_mark_moves_only_to_the_account_that_shows_it() {
    let mut wrong = Vec::new();
    // The first read shows the position or not, then that account reads flat.
    for first in [TradeMode::Demo, TradeMode::Contest, TradeMode::Real] {
        for shows in [true, false] {
            let dir = ScratchDir::new("mode-independent-mark");
            let (mut account, _lock, script) = long_on(&dir, TradeMode::Unknown);
            seconds(&mut account, 1, 10_000);
            moves(&script, (LOGIN, SERVER, first), !shows);
            seconds(&mut account, 30, 10_000);
            script.borrow_mut().flat = true;
            seconds(&mut account, 60, 10_000);
            // A real read frees it; a demo one only if it showed it.
            let expected = !shows && first != TradeMode::Real;
            if account.broker_exposed() != expected {
                wrong.push((first, shows, "first flat"));
            }
            moves(&script, (LOGIN, SERVER, TradeMode::Real), true);
            seconds(&mut account, 90, 10_000);
            if account.broker_exposed() {
                wrong.push((first, shows, "real flat"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Another login's demo showing the same position takes no mark.
#[test]
fn another_login_takes_no_open_mark() {
    let dir = ScratchDir::new("mode-independent-mark-login");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Unknown);
    seconds(&mut account, 1, 10_000);
    for name in [(LOGIN + 1, SERVER), (LOGIN, "OTHER-1")] {
        moves(&script, (name.0, name.1, TradeMode::Demo), false);
        seconds(&mut account, 30, 10_000);
        moves(&script, (name.0, name.1, TradeMode::Demo), true);
        seconds(&mut account, 60, 10_000);
        assert!(account.broker_exposed(), "{name:?}");
    }
}
