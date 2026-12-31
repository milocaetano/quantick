// A flatten the lock could not send belongs to the account it fired on: it
// waits for that one however long the outage, and goes to no other.

use quantick_trading::{LinkState, OrderIntent, VenueNotice};

use super::*;
use crate::fake_broker::Script;

/// One second of frames and prints at the same price: every popup shown.
fn second(account: &mut PaperAccount, at: i64) -> Vec<LockCloseNotice> {
    let mut said: Vec<_> = frame(account, at * 1_000).into_iter().collect();
    account.on_trade(&print(100 + u64::try_from(at).unwrap_or(0), 8_900));
    said.extend(account.take_lock_close());
    said
}

/// Long 1 on REAL past the limit, the link down since before the lock fired.
fn fired_in_an_outage(dir: &ScratchDir) -> Held {
    let (mut account, lock, script) = long_on(dir, TradeMode::Real);
    script.borrow_mut().link = Some(LinkState::Lost);
    script.borrow_mut().silent = true;
    account.on_trade(&print(3, 8_900));
    let waits = account.take_lock_close().expect("said while it waits");
    assert!(waits.message.contains("nothing was sent"), "{waits:?}");
    (account, lock, script)
}

#[test]
fn a_close_due_on_one_account_is_not_sent_on_another_and_waits_for_its_own() {
    for (login, server) in [(Some(7), None), (None, Some("OTHER-1"))] {
        let dir = ScratchDir::new("account-lock-due-other-account");
        let (mut account, _lock, script) = fired_in_an_outage(&dir);
        {
            let mut script = script.borrow_mut();
            (script.login, script.server) = (login, server);
            (script.link, script.silent) = (None, false);
        }
        let said: Vec<_> = (1..20).flat_map(|at| second(&mut account, at)).collect();
        assert_eq!(script.borrow().flattens, 0, "the other account's position");
        let [other] = said.as_slice() else {
            panic!("said once: {said:?}");
        };
        assert_eq!(other.title, "REAL: the lock sent no close for LOCKX");
        assert!(other.message.contains("51234567 at XPMT5-PRD"), "{other:?}");

        {
            let mut script = script.borrow_mut();
            (script.login, script.server) = (Some(51_234_567), Some("XPMT5-PRD"));
        }
        let said = second(&mut account, 20);
        assert_eq!(script.borrow().flattens, 1, "back on its own");
        assert_eq!(said[0].title, "REAL: the lock tried to close LOCKX");
        for at in 21..40 {
            let _ = second(&mut account, at);
        }
        assert_eq!(script.borrow().flattens, 1, "never a second");
    }
}

/// The account is back and its terminal lists nothing for a while, no order
/// either: the close waits for the position, after a visit elsewhere too.
#[test]
fn a_close_due_is_not_lost_while_the_account_back_lists_nothing() {
    for (hidden, visit) in [(1, false), (9, false), (3, true)] {
        let case = format!("{hidden} s, visit {visit}");
        let dir = ScratchDir::new("account-lock-due-nothing-listed");
        let (mut account, _lock, script) = fired_in_an_outage(&dir);
        {
            let mut script = script.borrow_mut();
            (script.link, script.silent) = (None, false);
            if visit {
                script.login = Some(7);
            }
        }
        if visit {
            for at in 1..5 {
                let _ = second(&mut account, at);
            }
        }
        script.borrow_mut().hide_position(true);
        script.borrow_mut().login = Some(51_234_567);
        for at in 10..10 + hidden {
            let said = second(&mut account, at);
            let closed = said.iter().any(|said| said.title.contains("is closed"));
            assert!(!closed, "{case}: {said:?}");
        }
        assert_eq!(script.borrow().flattens, 0, "{case}");
        script.borrow_mut().hide_position(false);
        for at in 30..50 {
            let _ = second(&mut account, at);
        }
        assert_eq!(script.borrow().flattens, 1, "{case}");
    }
}

/// The due close belongs to the other account: his own Flatten is not held.
#[test]
fn a_flatten_goes_out_on_the_account_shown_while_a_close_is_due_elsewhere() {
    let dir = ScratchDir::new("account-lock-due-flatten-elsewhere");
    let (mut account, _lock, script) = fired_in_an_outage(&dir);
    {
        let mut script = script.borrow_mut();
        (script.link, script.silent, script.login) = (None, false, Some(7));
    }
    for at in 1..5 {
        let _ = second(&mut account, at);
    }
    assert_eq!(script.borrow().flattens, 0);
    let _ = account.flatten();
    assert_eq!(script.borrow().flattens, 1);
}

/// The link is back before the first state in all of these: what is shown is
/// from before the outage, and the broker takes no close yet.
#[test]
fn a_close_due_goes_out_once_on_the_same_account_after_an_outage_of_any_length() {
    for seconds in [0, 1, 40, 3_600] {
        let dir = ScratchDir::new("account-lock-due-same-account");
        let (mut account, _lock, script) = fired_in_an_outage(&dir);
        for at in 1..=seconds {
            let _ = second(&mut account, at);
        }
        script.borrow_mut().link = None;
        for at in 1..=3 {
            let _ = second(&mut account, seconds + at);
        }
        assert_eq!(script.borrow().flattens, 0, "no state was read yet");
        script.borrow_mut().silent = false;
        for at in 4..30 {
            let _ = second(&mut account, seconds + at);
            assert_eq!(script.borrow().flattens, 1, "after {seconds} s");
        }
    }
}

/// The link drops and is back within one frame; the limit is passed before
/// the first state.
#[test]
fn a_close_due_right_after_a_short_drop_waits_for_the_first_state() {
    let dir = ScratchDir::new("account-lock-due-short-drop");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().silent = true;
    let dropped = VenueEvent::Notice(VenueNotice::LinkLost);
    script.borrow_mut().said.push(dropped);
    let _ = frame(&mut account, 0);
    let _ = second(&mut account, 1);
    assert_eq!(script.borrow().flattens, 0, "no state was read yet");
    script.borrow_mut().silent = false;
    for at in 2..20 {
        let _ = second(&mut account, at);
        assert_eq!(script.borrow().flattens, 1);
    }
}

#[test]
fn a_close_due_on_an_account_never_known_is_sent_nowhere_and_said() {
    let dir = ScratchDir::new("account-lock-due-unknown-account");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().link = Some(LinkState::NeverConnected);
    account.on_trade(&print(3, 8_900));
    let unknown = account.take_lock_close().expect("said when it fires");
    for part in ["was not known", "nothing will be", "press Flatten"] {
        assert!(unknown.message.contains(part), "{unknown:?}");
    }
    script.borrow_mut().link = None;
    let said: Vec<_> = (1..20).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(said, [unknown], "again once an account is there");
    assert_eq!(script.borrow().flattens, 0, "never by guess");
}

/// The terminal logs in again: its order is listed before its position is
/// read, and the broker takes no close until then.
#[test]
fn a_close_due_waits_for_the_position_when_only_an_order_is_listed() {
    let dir = ScratchDir::new("account-lock-due-order-first");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    assert!(rest_buy(&mut account, 8_000, Bracket::none()));
    account.on_trade(&print(3, 10_000));
    script.borrow_mut().link = Some(LinkState::Lost);
    account.on_trade(&print(4, 8_900));
    {
        let mut script = script.borrow_mut();
        (script.flat, script.unread) = (true, true);
        script.link = None;
    }
    for at in 1..4 {
        let _ = second(&mut account, at);
        assert!(!account.is_flat(), "the order is there");
    }
    assert_eq!(script.borrow().flattens, 0, "the position is not read yet");
    {
        let mut script = script.borrow_mut();
        (script.flat, script.unread) = (false, false);
    }
    for at in 4..20 {
        let _ = second(&mut account, at);
        assert_eq!(script.borrow().flattens, 1);
    }
}

/// #2767: the account read again lists the order and wrongly no position. The
/// lock's flatten would cancel the order and find nothing to close.
#[test]
fn a_close_due_waits_while_no_fill_shows_why_the_position_is_gone() {
    let dir = ScratchDir::new("account-lock-due-unproven");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    assert!(rest_buy(&mut account, 8_000, Bracket::none()));
    account.on_trade(&print(3, 10_000));
    script.borrow_mut().link = Some(LinkState::Lost);
    account.on_trade(&print(4, 8_900));
    script.borrow_mut().link = None;
    script.borrow_mut().hide_position(true);
    for at in 1..20 {
        let said = second(&mut account, at);
        let closed = said.iter().any(|said| said.title.contains("is closed"));
        assert!(!closed, "{said:?}");
    }
    assert_eq!(script.borrow().flattens, 0, "its order stays");
    script.borrow_mut().hide_position(false);
    for at in 20..40 {
        let _ = second(&mut account, at);
        assert_eq!(script.borrow().flattens, 1, "listed again, it is closed");
    }
}

/// The same with the loss closed and nothing listed since: that orders stay is
/// said.
#[test]
fn a_flatten_that_waits_for_a_fill_says_that_the_orders_stay() {
    let dir = ScratchDir::new("account-lock-due-orders-stay");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    assert!(rest_buy(&mut account, 8_000, Bracket::none()));
    let _ = account.close_position();
    script.borrow_mut().hide_position(true);
    account.on_trade(&print(3, 8_900));
    let toast = account.take_toast().unwrap_or_default();
    assert!(toast.contains("none of them is cancelled"), "{toast}");
    assert_eq!(script.borrow().flattens, 0);
}

/// Back with a position line that does not read: the close goes out, and is
/// not taken as done until the broker says what is open.
#[test]
fn a_close_due_goes_out_and_is_not_done_while_the_position_does_not_read() {
    let dir = ScratchDir::new("account-lock-due-position-unknown");
    let (mut account, _lock, script) = fired_in_an_outage(&dir);
    {
        let mut script = script.borrow_mut();
        script.position_unknown = true;
        (script.link, script.silent) = (None, false);
    }
    let said: Vec<_> = (1..40).flat_map(|at| second(&mut account, at)).collect();
    let titles: Vec<_> = said.iter().map(|said| said.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "REAL: the lock tried to close LOCKX",
            "REAL: close of LOCKX not confirmed"
        ]
    );
    assert_eq!(script.borrow().flattens, 1);
    script.borrow_mut().position_unknown = false;
    let said: Vec<_> = (40..50).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].title, "REAL: LOCKX is closed");
    assert_eq!(script.borrow().flattens, 1, "never a second");
}

/// REAL armed again, or its terminal logged out, before the first state is
/// read: the one try is kept for the first state (#2377).
#[test]
fn a_close_due_before_the_first_state_goes_out_once_after_it() {
    for logged_out in [false, true] {
        let dir = ScratchDir::new("account-lock-due-first-state");
        let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
        let away = |away: bool| {
            let mut script = script.borrow_mut();
            if logged_out {
                (script.logged_out, script.remembers) = (away, away);
            } else {
                (script.silent, script.unread) = (away, away);
            }
        };
        let venue = account.detach_broker().expect("held");
        away(true);
        account.attach_broker(venue);
        for at in 1..5 {
            let _ = second(&mut account, at);
        }
        assert_eq!(script.borrow().flattens, 0, "not spent: {logged_out}");
        away(false);
        for at in 5..20 {
            let _ = second(&mut account, at);
        }
        assert_eq!(script.borrow().flattens, 1, "once: {logged_out}");
    }
}

/// The app is closed with the lock's close waiting, refused, or unanswered:
/// the next run says so until the next date and sends nothing. One the broker
/// showed done is not said (#2377).
#[test]
fn after_a_restart_a_close_not_confirmed_is_said_for_the_day_and_not_sent() {
    use crate::trading_lock::store::{DAY_FILE, HostedLock};
    type Then = fn(&mut PaperAccount, &std::cell::RefCell<crate::fake_broker::Script>);
    fn seconds(account: &mut PaperAccount, from: i64) {
        for at in from..from + 20 {
            let _ = second(account, at);
        }
    }
    let lost: Then = |account, script| {
        script.borrow_mut().link = Some(LinkState::Lost);
        script.borrow_mut().silent = true;
        seconds(account, 1);
    };
    let cases: [(&str, Then, bool); 6] = [
        ("the link was down", lost, true),
        (
            "refused",
            |account, script| {
                script.borrow_mut().loses_flattens = true;
                let _ = second(account, 1);
                script.borrow_mut().said.push(close_refused());
                seconds(account, 2);
            },
            true,
        ),
        (
            "unanswered",
            |account, script| {
                script.borrow_mut().loses_flattens = true;
                script.borrow_mut().silent = true;
                seconds(account, 1);
            },
            true,
        ),
        ("filled", |account, _| seconds(account, 1), false),
        (
            "refused, then closed by hand",
            |account, script| {
                script.borrow_mut().loses_flattens = true;
                seconds(account, 1);
                script.borrow_mut().flat = true;
                seconds(account, 21);
            },
            false,
        ),
        (
            "closed in the terminal while the link was down",
            |account, script| {
                script.borrow_mut().link = Some(LinkState::Lost);
                script.borrow_mut().silent = true;
                seconds(account, 1);
                {
                    let mut script = script.borrow_mut();
                    (script.link, script.silent, script.flat) = (None, false, true);
                }
                seconds(account, 21);
            },
            false,
        ),
    ];
    for (name, then, said) in cases {
        let dir = ScratchDir::new("account-lock-due-restart");
        let [rules, day] = ["trading-lock.toml", DAY_FILE].map(|file| dir.path().join(file));
        let open = |date: i64| {
            let hosted = HostedLock::open(rules.clone(), day.clone());
            let date = CivilDate::from_ymd(2026, 12, date);
            hosted.handle.tell(0, date, ClockTime::hm(9, 0));
            hosted
        };
        let first = open(3);
        let set = first.handle.set_rules(budget_rules(LockMode::Refuse));
        set.expect("a quiet day");
        let (mut account, _, script) = long_on(&dir, TradeMode::Real);
        account.set_trading_lock(first.handle.clone());
        then(&mut account, &script);
        assert!(first.handle.report().unconfirmed_closes.is_empty());
        assert!(
            !first.handle.files_fault(),
            "{name}: this run has its popup"
        );
        first.save();
        drop(account);

        for run in 0..2 {
            let again = open(3);
            let dir = ScratchDir::new("account-lock-due-restarted");
            let (mut account, _, script) = long_on(&dir, TradeMode::Real);
            account.set_trading_lock(again.handle.clone());
            seconds(&mut account, 1);
            assert_eq!(script.borrow().flattens, 0, "{name}: never again");
            let closes = again.handle.report().unconfirmed_closes;
            assert_eq!(closes.len(), usize::from(said), "{name}, run {run}");
            assert_eq!(again.handle.files_fault(), said, "{name}, run {run}");
            for close in closes {
                for part in ["REAL", "LOCKX on account 51234567 at XPMT5-PRD", "by hand"] {
                    assert!(close.contains(part), "{name}: {close}");
                }
            }
            again.save();
        }
        let next = open(4);
        assert!(!next.handle.files_fault(), "{name}: it ends with the day");
    }
}

/// The lock fires with an order listed and no proof that the position is gone;
/// once it is proven gone, no close was left to confirm.
#[test]
fn a_close_due_beside_orders_alone_is_kept_until_the_position_is_proven_gone() {
    let dir = ScratchDir::new("account-lock-due-orders-kept");
    let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
    assert!(rest_buy(&mut account, 8_000, Bracket::none()));
    let _ = account.close_position();
    script.borrow_mut().hide_position(true);
    account.on_trade(&print(3, 8_900));
    assert_eq!(lock.closes_kept(), 1, "it may still be open");
    script.borrow_mut().hide_position(false);
    for at in 1..20 {
        let _ = second(&mut account, at);
    }
    assert_eq!(script.borrow().flattens, 1, "its order is cancelled");
    assert_eq!(lock.closes_kept(), 0);
}

/// Two contracts of one asset share a day: what one shows done says nothing of
/// the other, and both records of the day keep theirs.
#[test]
fn a_close_done_in_one_contract_leaves_the_others_due() {
    use crate::kept_day::{CloseDue, KeptDay};
    use crate::trading_lock::RouteAsset;
    let due = |symbol: &str| CloseDue {
        symbol: symbol.to_owned(),
        account: None,
        flat: None,
    };
    let at = RouteAsset {
        route: Route::Real,
        asset: "WIN",
    };
    let key = at.key();
    let day = || {
        let mut day = KeptDay::new("2026-12-03".to_owned());
        day.lock(&key, crate::kept_day::DayLock::Manual, true, 0);
        day
    };
    let mut ours = day();
    assert!(ours.close_is_due(&key, due("WINZ26")));
    assert!(!ours.close_is_due(&key, due("WINZ26")), "known");
    assert!(ours.close_is_due(&key, due("WING27")));
    assert!(ours.close_is_done(&key, "WING27"));
    assert!(!ours.close_is_done(&key, "WING27"), "gone");

    let joins: [fn(&mut KeptDay, KeptDay); 2] = [KeptDay::strictest, KeptDay::keep_locks_of];
    for join in joins {
        let mut other = day();
        other.close_is_due(&key, due("WINZ26"));
        other.close_is_due(&key, due("WING27"));
        let mut both = ours.clone();
        join(&mut both, other);
        let read = KeptDay::from_text(&both.to_text().expect("written")).expect("read");
        let symbols: Vec<_> = read.closes_due().map(|(_, due)| &*due.symbol).collect();
        assert_eq!(symbols, ["WINZ26", "WING27"], "each once");
    }
}

/// The link drops as the lock fires, and the broker moves to a chart of
/// another symbol. Of another asset, its own close is followed instead; of the
/// same one, nothing is sent there. Each close is done once its own chart shows
/// nothing open.
#[test]
fn a_close_no_longer_followed_is_done_once_its_symbol_shows_nothing_open() {
    for (other_asset, closes) in [("WIN", 0), ("WDO", 1)] {
        let dir = ScratchDir::new("account-lock-due-two-symbols");
        let (mut first, lock, script) = long_on(&dir, TradeMode::Real);
        first.set_lock_asset("WIN");
        let mut other = PaperAccount::with_trades_dir(dir.path().join("other"));
        other.set_symbol("OTHER");
        other.set_trading_lock(lock.clone());
        other.set_lock_asset(other_asset);
        script.borrow_mut().link = Some(LinkState::Lost);
        script.borrow_mut().silent = true;
        first.on_trade(&print(3, 8_900));
        assert_eq!(lock.closes_kept(), 1, "{other_asset}");

        // The double keeps its position, so OTHER shows one of its own.
        other.attach_broker(first.detach_broker().expect("held"));
        {
            let mut script = script.borrow_mut();
            (script.link, script.silent, script.loses_flattens) = (None, false, true);
        }
        for at in 1..20 {
            let _ = second(&mut other, at);
        }
        assert_eq!(script.borrow().flattens, closes, "{other_asset}");
        let kept = 1 + usize::try_from(closes).expect("small");
        assert_eq!(lock.closes_kept(), kept, "{other_asset}: still open");
        script.borrow_mut().flat = true;
        for at in 20..40 {
            let _ = second(&mut other, at);
        }
        assert_eq!(lock.closes_kept(), 1, "{other_asset}: LOCKX not read");
        first.attach_broker(other.detach_broker().expect("held"));
        for at in 40..45 {
            let _ = second(&mut first, at);
        }
        assert_eq!(lock.closes_kept(), 1, "{other_asset}: too soon to say");
        for at in 45..60 {
            let _ = second(&mut first, at);
        }
        assert_eq!(lock.closes_kept(), 0, "{other_asset}");
    }
}

/// Refused, then another account logs in: what that one shows says nothing of
/// the close; the first one back, with nothing open, does.
#[test]
fn a_close_refused_before_a_login_change_is_done_on_its_own_account_alone() {
    let dir = ScratchDir::new("account-lock-due-login-and-back");
    let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    let _ = second(&mut account, 1);
    script.borrow_mut().said.push(close_refused());
    let _ = second(&mut account, 2);
    {
        let mut script = script.borrow_mut();
        let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
        script.said.push(changed);
        (script.login, script.flat) = (Some(7), true);
    }
    for at in 3..30 {
        let _ = second(&mut account, at);
    }
    assert_eq!(lock.closes_kept(), 1, "another account's");
    script.borrow_mut().login = Some(51_234_567);
    for at in 30..50 {
        let _ = second(&mut account, at);
    }
    assert_eq!(lock.closes_kept(), 0);
}

/// Nothing is listed and nothing shows why: the position may be open.
#[test]
fn a_firing_while_the_position_is_gone_without_a_fill_is_kept() {
    let dir = ScratchDir::new("account-lock-due-hidden");
    let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
    let _ = account.close_position();
    script.borrow_mut().hide_position(true);
    account.on_trade(&print(3, 8_900));
    assert_eq!(lock.closes_kept(), 1);
    script.borrow_mut().hide_position(false);
    for at in 1..20 {
        let _ = second(&mut account, at);
    }
    assert_eq!(lock.closes_kept(), 0, "read as closed");
}

/// The broker is back on a chart of `OTHER`, another contract of the asset, with
/// one lot open there.
fn on_the_other_contract(account: &mut PaperAccount, script: &std::cell::RefCell<Script>) {
    let _ = account.set_symbol("OTHER");
    let mut script = script.borrow_mut();
    (script.link, script.silent, script.flat) = (None, false, false);
}

/// One lot bought past the lock, as one made elsewhere would show.
fn at_the_venue(account: &mut PaperAccount, intent: OrderIntent) {
    let events = account.venue_mut().submit(intent);
    account.handle_events(events);
}

/// #2860: the close waits for the contract the lock fired on. The other one is
/// left alone, orders included, and the popup names both, once.
#[test]
fn a_close_due_on_one_contract_is_not_sent_on_another_and_waits_for_its_own() {
    for (name, open, working) in [
        ("a position", true, false),
        ("an order alone", false, true),
        ("both", true, true),
        ("nothing", false, false),
    ] {
        let dir = ScratchDir::new("account-lock-due-other-contract");
        let (mut account, lock, script) = fired_in_an_outage(&dir);
        on_the_other_contract(&mut account, &script);
        script.borrow_mut().flat = !open;
        if working {
            let price = Decimal::from(8_000);
            at_the_venue(
                &mut account,
                OrderIntent::limit(Side::Buy, Decimal::ONE, price),
            );
        }
        let orders = account.venue().working_orders().len();
        assert_eq!(orders, usize::from(working), "{name}");
        let said: Vec<_> = (1..20).flat_map(|at| second(&mut account, at)).collect();
        assert_eq!(script.borrow().flattens, 0, "{name}: not this contract's");
        assert_eq!(account.venue().working_orders().len(), orders, "{name}");
        let [popup] = said.as_slice() else {
            panic!("{name}: said once: {said:?}");
        };
        assert_eq!(popup.title, "REAL: LOCKX may still have to be closed");
        assert!(
            popup.message.contains("in OTHER is left to you"),
            "{popup:?}"
        );
        assert_eq!(lock.closes_kept(), 1, "{name}: LOCKX alone");

        script.borrow_mut().flat = false;
        let _ = account.set_symbol("LOCKX");
        let said = second(&mut account, 20);
        assert_eq!(script.borrow().flattens, 1, "{name}: back on its own");
        assert_eq!(said[0].title, "REAL: the lock tried to close LOCKX");
        for symbol in ["LOCKX", "OTHER", "LOCKX"] {
            let _ = account.set_symbol(symbol);
            for at in 21..30 {
                let _ = second(&mut account, at);
            }
        }
        assert_eq!(script.borrow().flattens, 1, "{name}: never a second");
    }
}

/// The close went out at once: that the other contract is the trader's is said
/// there once, and only while something is open in it.
#[test]
fn after_the_close_was_sent_the_other_contract_is_said_to_be_the_traders() {
    let dir = ScratchDir::new("account-lock-due-left-open");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    let _ = second(&mut account, 1);
    assert_eq!(script.borrow().flattens, 1);
    let quiet: Vec<_> = (2..20).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(quiet, []);
    let _ = account.set_symbol("OTHER");
    let quiet: Vec<_> = (20..30).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(quiet, [], "nothing is open there");
    at_the_venue(&mut account, OrderIntent::market(Side::Buy, Decimal::ONE));
    let said: Vec<_> = (30..50).flat_map(|at| second(&mut account, at)).collect();
    let [popup] = said.as_slice() else {
        panic!("said once: {said:?}");
    };
    assert_eq!(popup.title, "REAL: the lock closes nothing in OTHER");
    assert!(popup.message.contains("fired on LOCKX"), "{popup:?}");
    assert!(!popup.message.contains("may still be open"), "{popup:?}");
    assert_eq!(script.borrow().flattens, 1, "never a second");
}

/// The wait for the close's result ends in the very poll that first reads the
/// other contract: both are said, one after the other.
#[test]
fn the_other_contract_is_said_after_a_close_not_confirmed_in_the_same_poll() {
    let dir = ScratchDir::new("account-lock-due-same-poll");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    let _ = second(&mut account, 1);
    let _ = account.set_symbol("OTHER");
    let mut titles = Vec::new();
    for at in 2..30 {
        script.borrow_mut().flat = at < 12;
        let said = frame(&mut account, at * 1_000).map(|said| said.title);
        titles.extend(said.map(|title| (at, title)));
    }
    let titles: Vec<_> = titles
        .iter()
        .map(|(at, said)| (*at, said.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            (12, "REAL: close of LOCKX not confirmed"),
            (13, "REAL: the lock closes nothing in OTHER"),
        ]
    );
}

/// The close was sent, then never reached the broker: the other contract, told of
/// the one, is told that it waits again.
#[test]
fn a_close_taken_back_is_said_again_on_the_other_contract() {
    let dir = ScratchDir::new("account-lock-due-taken-back");
    let (mut account, _lock, script) = long_on(&dir, TradeMode::Real);
    script.borrow_mut().loses_flattens = true;
    let _ = second(&mut account, 1);
    let _ = account.set_symbol("OTHER");
    let said: Vec<_> = (2..5).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].title, "REAL: the lock closes nothing in OTHER");
    assert!(said[0].message.contains("LOCKX may still be open too"));

    let _ = account.set_symbol("LOCKX");
    let never_reached = VenueNotice::OtherAccount {
        request: quantick_trading::VenueRequest::Close,
        made_for: Some("51234567 at XPMT5-PRD".into()),
        logged_in: None,
        exit: true,
    };
    (script.borrow_mut().said).push(VenueEvent::Notice(never_reached));
    script.borrow_mut().silent = true;
    let _ = second(&mut account, 5);
    let _ = account.set_symbol("OTHER");
    script.borrow_mut().silent = false;
    let said: Vec<_> = (6..12).flat_map(|at| second(&mut account, at)).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].title, "REAL: LOCKX may still have to be closed");
    assert_eq!(script.borrow().flattens, 1, "nothing for OTHER");
    let _ = account.set_symbol("LOCKX");
    let _ = second(&mut account, 12);
    assert_eq!(script.borrow().flattens, 2, "the first one was never sent");
}

/// Nothing was open or working when the lock fired: what is open later, on that
/// contract or another, is said and left to the trader.
#[test]
fn a_firing_with_nothing_open_sends_nothing_later_and_says_so() {
    for symbol in ["LOCKX", "OTHER"] {
        let dir = ScratchDir::new("account-lock-due-no-contract");
        let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
        let _ = account.close_position();
        account.on_trade(&print(3, 8_900));
        assert!(lock.flatten_due(account.lock_at()).is_some(), "it fired");
        assert!(account.is_flat());
        let quiet: Vec<_> = (1..20).flat_map(|at| second(&mut account, at)).collect();
        assert_eq!(quiet, [], "nothing to say while nothing is open");

        let _ = account.set_symbol(symbol);
        at_the_venue(&mut account, OrderIntent::market(Side::Buy, Decimal::ONE));
        let said: Vec<_> = (20..40).flat_map(|at| second(&mut account, at)).collect();
        assert_eq!(script.borrow().flattens, 0, "{symbol}");
        let [popup] = said.as_slice() else {
            panic!("{symbol}: said once: {said:?}");
        };
        assert_eq!(
            popup.title,
            format!("REAL: the lock sent no close for {symbol}")
        );
        assert!(popup.message.contains("close it by hand"), "{popup:?}");
    }
}

/// The login changes as the close waits, and the chart too: the popup names the
/// contract the lock fired on, and the close still waits for both.
#[test]
fn a_close_due_waits_for_its_contract_and_its_account_together() {
    let dir = ScratchDir::new("account-lock-due-contract-and-account");
    let (mut account, _lock, script) = fired_in_an_outage(&dir);
    on_the_other_contract(&mut account, &script);
    script.borrow_mut().login = Some(7);
    let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
    script.borrow_mut().said.push(changed);
    let said: Vec<_> = (1..20).flat_map(|at| second(&mut account, at)).collect();
    let messages: Vec<_> = said.iter().map(|said| said.message.as_str()).collect();
    let words = messages.join("\n");
    assert!(
        words.contains("fired on LOCKX on account 51234567"),
        "{words}"
    );
    assert!(!words.contains("fired on OTHER"), "{words}");
    let _ = account.set_symbol("LOCKX");
    let _ = second(&mut account, 20);
    assert_eq!(script.borrow().flattens, 0, "its contract, another account");
    script.borrow_mut().login = Some(51_234_567);
    let _ = account.set_symbol("OTHER");
    let _ = second(&mut account, 21);
    assert_eq!(script.borrow().flattens, 0, "its account, another contract");
    let _ = account.set_symbol("LOCKX");
    let _ = second(&mut account, 22);
    assert_eq!(script.borrow().flattens, 1);
}

/// A demo and a contest account share a route: the lock's close of one is
/// neither sent to the other nor shown done by it.
#[test]
fn a_close_due_on_an_account_is_not_done_by_one_of_another_mode() {
    let dir = ScratchDir::new("account-lock-due-other-mode");
    let (mut account, lock, script) = long_on(&dir, TradeMode::Demo);
    script.borrow_mut().loses_flattens = true;
    account.on_trade(&print(3, 8_900));
    let _ = second(&mut account, 1);
    assert_eq!(lock.closes_kept(), 1);
    {
        let mut script = script.borrow_mut();
        let changed = VenueEvent::Notice(VenueNotice::AccountChanged);
        script.said.push(changed);
        script.trade_mode = Some(TradeMode::Contest);
        script.flat = true;
    }
    for at in 2..40 {
        let _ = second(&mut account, at);
    }
    assert_eq!(
        lock.closes_kept(),
        1,
        "the other account shows nothing of it"
    );
}

/// The files as a day before the trade mode joined the account's name holds
/// them: the account is login and server in words.
#[test]
fn a_locked_day_and_a_waiting_close_saved_before_are_still_found() {
    use crate::trading_lock::RouteAsset;
    use crate::trading_lock::store::{DAY_FILE, HostedLock};
    let dir = ScratchDir::new("account-lock-saved-before");
    let [rules, day] = ["trading-lock.toml", DAY_FILE].map(|file| dir.path().join(file));
    let record = dir.path().join("trading-lock-day.record.toml");
    std::fs::write(
        &day,
        "version = 1\n[day]\nsession_date = \"2026-12-03\"\n\
         [day.rules.daily_loss]\nenabled = true\nlimit_points = \"1200\"\n\
         [day.routes.real]\nnet_points = \"-1455\"\ngross_loss_points = \"1455\"\n\
         locked = \"day loss -1455 passed your limit of -1200 pts\"\n",
    )
    .expect("written");
    std::fs::write(
        record,
        "version = 1\n[day]\nsession_date = \"2026-12-03\"\n\
         [day.routes.real]\nrefuses = true\n\
         [day.routes.real.ledger]\nnet_points = \"-1455\"\ngross_loss_points = \"1455\"\n\
         locked = \"day loss -1455 passed your limit of -1200 pts\"\n\
         [[day.routes.real.closes_due]]\nsymbol = \"LOCKX\"\n\
         account = \"51234567 at XPMT5-PRD\"\n",
    )
    .expect("written");

    let hosted = HostedLock::open(rules, day);
    let date = CivilDate::from_ymd(2026, 12, 3);
    hosted.handle.tell(0, date, ClockTime::hm(9, 0));
    let report = hosted.handle.report();
    let real = report.routes.iter().find(|view| view.route == "real");
    assert!(real.is_some_and(|view| view.locked), "{report:?}");
    let [close] = report.unconfirmed_closes.as_slice() else {
        panic!("one waiting close: {report:?}");
    };
    assert!(
        close.contains("LOCKX on account 51234567 at XPMT5-PRD"),
        "{close}"
    );
    let at = RouteAsset::from(Route::Real);
    assert!(hosted.handle.flatten_due(at).is_none(), "said, never sent");
}
