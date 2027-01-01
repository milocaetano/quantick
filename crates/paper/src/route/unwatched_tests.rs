//! When a broker position leaves the lock's watch, and when it comes back.
//! Tab 1 is on WINZ26 with the position, tab 2 on WDOZ26.

use super::*;
use crate::route::UnwatchedNotice;
use crate::trading_lock::{ClockTime, LockHandle, LockMode, LockRules, RouteAsset, TradingLock};

const REPLAY: SourceFacts = SourceFacts {
    source_routes: false,
    replay: true,
    ..LIVE
};

/// Long 1 WINZ26 on `mode`, watched by a lock that would close it.
fn long_on_win(mode: TradeMode) -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    long_on_win_under(mode, rules)
}

fn long_on_win_under(mode: TradeMode, rules: LockRules) -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let (mut desk, mut tabs, script) = armed(mode);
    let _ = (tabs.accounts.get_mut(&2).expect("tab 2")).set_symbol("WDOZ26");
    let lock = LockHandle::new(TradingLock::new(rules, None));
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 3);
    lock.tell(0, date, ClockTime::hm(9, 0));
    for account in tabs.accounts.values_mut() {
        account.set_trading_lock(lock.clone());
    }
    go_long(tabs.active());
    script.borrow_mut().position_on = Some("WINZ26".to_owned());
    for now_ms in [0, 100] {
        assert_eq!(said(&mut desk, &mut tabs, LIVE, now_ms), None, "watched");
    }
    (desk, tabs, script)
}

/// One frame: the popup's new content, if it changed.
fn said(
    desk: &mut BrokerDesk,
    tabs: &mut Tabs,
    source: SourceFacts,
    now_ms: i64,
) -> Option<UnwatchedNotice> {
    desk.frame(tabs, source, now_ms);
    tabs.active().take_unwatched()
}

fn quiet(desk: &mut BrokerDesk, tabs: &mut Tabs, source: SourceFacts, from_ms: i64) {
    for tick in 0..5 {
        let notice = said(desk, tabs, source, from_ms + tick * 100);
        assert_eq!(notice, None, "nothing new at {tick}");
    }
}

fn gone(notice: Option<UnwatchedNotice>) {
    assert_eq!(notice, Some(UnwatchedNotice::default()), "taken away");
}

/// Tab 2 in front with something of its own open there: the venue goes to it,
/// and WIN's position is out of sight.
fn away(tabs: &mut Tabs, script: &Rc<RefCell<Script>>) {
    script.borrow_mut().open_on = vec!["WDOZ26".to_owned(), "WINZ26".to_owned()];
    tabs.active = 2;
}

/// Nothing but the one entry that opened the position ever left.
fn sent_nothing(script: &Rc<RefCell<Script>>) {
    let script = script.borrow();
    assert_eq!((script.submits, script.flattens, script.halts), (1, 0, 0));
}

/// Back to Simulated with the position left at the broker: the tab is free.
fn let_go(desk: &mut BrokerDesk, tabs: &mut Tabs) {
    let leave = RouteRequest::new(Route::Sim, Actor::Trader, Some(Leave::LeaveAtBroker));
    desk.request(tabs, LIVE, leave).expect("left there");
}

#[test]
fn another_tab_or_asset_leaves_the_position_unwatched_until_it_is_back() {
    for by_tab in [true, false] {
        let mode = if by_tab {
            TradeMode::Real
        } else {
            TradeMode::Demo
        };
        let (mut desk, mut tabs, script) = long_on_win(mode);
        if !by_tab {
            let_go(&mut desk, &mut tabs);
        }
        let go = |tabs: &mut Tabs| {
            if by_tab {
                away(tabs, &script);
            } else {
                let _ = tabs.active().set_symbol("WDOZ26");
            }
        };
        go(&mut tabs);
        let notice = said(&mut desk, &mut tabs, LIVE, 200).expect("said at once");
        let title = if by_tab { "REAL" } else { "DEMO" };
        assert_eq!(
            notice.title,
            format!("{title}: the lock no longer watches WINZ26")
        );
        for part in [
            "last known LONG 1",
            "moved to another asset",
            "sends no close for it while it is out of sight",
            "Stops already at the broker stay there",
            "put that asset on screen",
        ] {
            assert!(notice.message.contains(part), "{}", notice.message);
        }
        assert_eq!(notice.positions.len(), 1);
        quiet(&mut desk, &mut tabs, LIVE, 300);

        if by_tab {
            tabs.active = 1;
        } else {
            // Let go, the venue is watched again once the account is armed.
            let _ = tabs.active().set_symbol("WINZ26");
            let arm = RouteRequest::new(Route::Demo, Actor::Trader, None);
            desk.request(&mut tabs, LIVE, arm).expect("DEMO arms again");
        }
        gone(said(&mut desk, &mut tabs, LIVE, 1_000));
        if !by_tab {
            let_go(&mut desk, &mut tabs);
        }
        go(&mut tabs);
        let again = said(&mut desk, &mut tabs, LIVE, 1_100).expect("left again");
        assert_eq!(again.positions, notice.positions, "the same position");
        sent_nothing(&script);
    }
}

/// With nothing of its own open there, the venue stays with the position: it
/// is still watched and nothing is said.
#[test]
fn another_tab_the_venue_does_not_follow_says_nothing() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    tabs.active = 2;
    quiet(&mut desk, &mut tabs, LIVE, 200);
    sent_nothing(&script);
}

/// The chart closed after Simulated took the position's tab with the venue.
#[test]
fn a_closed_chart_is_said_as_that() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    let_go(&mut desk, &mut tabs);
    quiet(&mut desk, &mut tabs, LIVE, 200);
    tabs.active = 2;
    tabs.accounts.remove(&1);
    let notice = said(&mut desk, &mut tabs, LIVE, 1_000).expect("said");
    assert!(
        notice.message.contains("its chart was closed"),
        "{}",
        notice.message
    );
    sent_nothing(&script);
}

#[test]
fn a_position_closed_meanwhile_is_taken_away_once_that_is_read() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    away(&mut tabs, &script);
    assert!(said(&mut desk, &mut tabs, LIVE, 200).is_some());
    // Closed in the terminal, and back on WIN.
    script.borrow_mut().position_on = Some("nothing".to_owned());
    script.borrow_mut().open_on.clear();
    tabs.active = 1;
    let notices: Vec<_> = (3..9)
        .filter_map(|tick| said(&mut desk, &mut tabs, LIVE, tick * 100))
        .collect();
    assert_eq!(notices, [UnwatchedNotice::default()], "taken away, once");
    let toast = desk.take_toast().unwrap_or_default();
    assert!(
        toast.ends_with("REAL: the broker reports no open position in WINZ26"),
        "{toast}"
    );
    sent_nothing(&script);
}

/// With nothing the lock would close by itself, no popup and no word of the
/// lock: a toast, once.
#[test]
fn a_position_the_lock_would_not_close_gets_only_a_toast() {
    let limit = |change: fn(&mut LockRules)| {
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = true;
        change(&mut rules);
        rules
    };
    for rules in [
        limit(|rules| rules.daily_loss.enabled = false),
        limit(|rules| rules.auto_flatten.enabled = false),
        limit(|rules| rules.enabled = false),
        limit(|rules| rules.mode = LockMode::Warn),
    ] {
        for logout in [false, true] {
            let (mut desk, mut tabs, script) = long_on_win_under(TradeMode::Demo, rules.clone());
            if logout {
                script.borrow_mut().logged_out = true;
            } else {
                away(&mut tabs, &script);
            }
            assert_eq!(said(&mut desk, &mut tabs, LIVE, 200), None, "no popup");
            let toast = desk.take_toast().unwrap_or_default();
            let left = "DEMO: Quantick no longer reads WINZ26 (last known LONG 1)";
            assert!(toast.ends_with(left), "{toast}");
            assert_eq!(toast.contains("logged out"), logout, "{toast}");
            assert!(!toast.contains("lock"), "{toast}");
            quiet(&mut desk, &mut tabs, LIVE, 300);
            assert_eq!(desk.take_toast(), None, "once");
            sent_nothing(&script);
        }
    }
}

/// The lock closes once a day: after that it has nothing left to promise.
#[test]
fn a_lock_that_used_its_close_is_not_named() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    let account = tabs.active();
    let lock = account.trading_lock().expect("a lock").clone();
    let asset = account.lock_at().asset.to_owned();
    let at = RouteAsset {
        route: Route::Real,
        asset: &asset,
    };
    let seat = lock.seat();
    seat.tell_open(at, Some(Decimal::from(-1_100)));
    assert!(lock.check_flatten(at).is_some(), "fired");
    assert!(lock.closes(at), "due and not claimed");
    assert!(lock.claim_flatten(at));
    assert!(!lock.closes(at));
    quiet(&mut desk, &mut tabs, LIVE, 200);
    away(&mut tabs, &script);
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
    let toast = desk.take_toast().unwrap_or_default();
    assert!(toast.contains("no longer reads WINZ26"), "{toast}");
}

/// Logged out on WIN, logged in again with WDO on screen: the logout is no
/// longer what hides the position.
#[test]
fn a_login_on_another_asset_changes_the_reason() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    script.borrow_mut().logged_out = true;
    assert!(said(&mut desk, &mut tabs, LIVE, 200).is_some());
    away(&mut tabs, &script);
    quiet(&mut desk, &mut tabs, LIVE, 300);
    script.borrow_mut().logged_out = false;
    let notice = said(&mut desk, &mut tabs, LIVE, 1_000).expect("another reason");
    assert!(notice.message.contains("moved to another asset"));
    assert!(!notice.message.contains("logged out"));
}

#[test]
fn a_logout_says_its_own_reason_and_a_login_takes_it_away() {
    for back_in_time in [true, false] {
        let (mut desk, mut tabs, script) = long_on_win(TradeMode::Demo);
        script.borrow_mut().logged_out = true;
        let notice = said(&mut desk, &mut tabs, LIVE, 5_000).expect("said at once");
        assert_eq!(notice.title, "DEMO: the lock no longer watches WINZ26");
        assert!(notice.message.contains("the terminal is logged out"));
        let toast = desk.take_toast().unwrap_or_default();
        assert!(toast.contains("the terminal is logged out"), "{toast}");
        quiet(&mut desk, &mut tabs, LIVE, 5_100);
        let mut after = 9_000;
        if !back_in_time {
            after = 5_000 + RECONNECT_GRACE_MS;
            quiet(&mut desk, &mut tabs, LIVE, after);
            assert_eq!(desk.route().last_disarm(), Some((Disarm::LoggedOut, 5_000)));
            let toast = desk.take_toast().unwrap_or_default();
            assert!(toast.contains("the terminal is logged out"), "{toast}");
        }
        // Logged in again, the venue parked on its chart is watched again.
        script.borrow_mut().logged_out = false;
        gone(said(&mut desk, &mut tabs, LIVE, after + 1_000));
        sent_nothing(&script);
    }
}

#[test]
fn another_login_says_its_own_reason() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    script.borrow_mut().login = Some(7);
    script.borrow_mut().position_on = Some("nothing".to_owned());
    let notice = said(&mut desk, &mut tabs, LIVE, 200).expect("said");
    assert!(
        notice.message.contains("changed account"),
        "{}",
        notice.message
    );
    quiet(&mut desk, &mut tabs, LIVE, 300);
    sent_nothing(&script);
}

/// A case's name and what makes the state without the position untrusted.
type Untrusted = (&'static str, fn(&mut Script));

/// A terminal on its way out lists no position first, or cannot list any.
#[test]
fn a_logout_after_a_state_without_the_position_is_still_said() {
    let untrusted: [Untrusted; 5] = [
        ("one state", |_| {}),
        ("account unread", |script| {
            script.reconcile.account_unread = true
        }),
        ("venue unread", |script| script.unread = true),
        ("position unknown", |script| script.position_unknown = true),
        ("position unproven", |script| script.unproven = true),
    ];
    for (name, untrust) in untrusted {
        let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
        script.borrow_mut().position_on = Some("nothing".to_owned());
        untrust(&mut script.borrow_mut());
        let states = if name == "one state" { 1 } else { 5 };
        for tick in 0..states {
            let notice = said(&mut desk, &mut tabs, LIVE, 200 + tick * 100);
            assert_eq!(notice, None, "nothing yet: {name}");
        }
        script.borrow_mut().logged_out = true;
        let notice = said(&mut desk, &mut tabs, LIVE, 1_000).expect(name);
        assert!(
            notice.message.contains("the terminal is logged out"),
            "{name}"
        );
        sent_nothing(&script);
    }
}

/// One state without the position is a close when the trader then moves on.
#[test]
fn a_close_read_once_before_a_switch_says_nothing() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    script.borrow_mut().position_on = Some("nothing".to_owned());
    assert_eq!(said(&mut desk, &mut tabs, LIVE, 200), None);
    script.borrow_mut().silent = true;
    away(&mut tabs, &script);
    quiet(&mut desk, &mut tabs, LIVE, 300);
}

/// A dismissal must not outlive the position: one opened after it was read
/// closed has other keys, though the venue's ticket and the size are the same.
#[test]
fn a_position_opened_after_a_close_has_keys_of_its_own() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    away(&mut tabs, &script);
    let first = said(&mut desk, &mut tabs, LIVE, 200).expect("said");
    script.borrow_mut().open_on.clear();
    tabs.active = 1;
    gone(said(&mut desk, &mut tabs, LIVE, 300));
    script.borrow_mut().position_on = Some("nothing".to_owned());
    quiet(&mut desk, &mut tabs, LIVE, 400);
    script.borrow_mut().position_on = Some("WINZ26".to_owned());
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
    away(&mut tabs, &script);
    let next = said(&mut desk, &mut tabs, LIVE, 2_000).expect("said");
    assert_ne!(next.positions, first.positions);
}

/// A venue may state a close once and no more, or never prove it.
#[test]
fn a_close_stated_once_or_unproven_still_ends_the_opening() {
    for while_away in [false, true] {
        let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
        away(&mut tabs, &script);
        let first = said(&mut desk, &mut tabs, LIVE, 200).expect("said");
        if !while_away {
            tabs.active = 1;
            gone(said(&mut desk, &mut tabs, LIVE, 300));
        }
        script.borrow_mut().position_on = Some("nothing".to_owned());
        script.borrow_mut().unproven = while_away;
        if while_away {
            script.borrow_mut().open_on.clear();
            tabs.active = 1;
        }
        let _ = said(&mut desk, &mut tabs, LIVE, 400);
        script.borrow_mut().silent = !while_away;
        let _ = said(&mut desk, &mut tabs, LIVE, 500);
        script.borrow_mut().position_on = Some("WINZ26".to_owned());
        script.borrow_mut().unproven = false;
        let _ = said(&mut desk, &mut tabs, LIVE, 600);
        script.borrow_mut().silent = false;
        away(&mut tabs, &script);
        let next = said(&mut desk, &mut tabs, LIVE, 2_000).expect("said");
        assert_ne!(next.positions, first.positions, "away {while_away}");
        sent_nothing(&script);
    }
}

/// A dismissal covers what was on screen: a later logout is news.
#[test]
fn a_logout_has_a_key_the_tab_change_did_not_have() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    away(&mut tabs, &script);
    let moved = said(&mut desk, &mut tabs, LIVE, 200).expect("said");
    tabs.active = 1;
    gone(said(&mut desk, &mut tabs, LIVE, 300));
    script.borrow_mut().logged_out = true;
    let out = said(&mut desk, &mut tabs, LIVE, 400).expect("said");
    assert!(
        out.positions
            .iter()
            .any(|key| !moved.positions.contains(key))
    );
    assert!(
        moved
            .positions
            .iter()
            .all(|key| out.positions.contains(key))
    );
}

#[test]
fn a_flat_account_and_the_simulator_say_nothing() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    script.borrow_mut().position_on = Some("nothing".to_owned());
    quiet(&mut desk, &mut tabs, LIVE, 200);
    tabs.active = 2;
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
    script.borrow_mut().logged_out = true;
    quiet(&mut desk, &mut tabs, LIVE, 2_000);

    let mut desk = BrokerDesk::new();
    let mut tabs = Tabs::new();
    go_long(tabs.active());
    quiet(&mut desk, &mut tabs, LIVE, 0);
    tabs.active = 2;
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
}

/// A close read in the frame that also lets the venue go is a known close.
#[test]
fn a_parked_position_that_closes_says_nothing() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    let_go(&mut desk, &mut tabs);
    quiet(&mut desk, &mut tabs, LIVE, 200);
    script.borrow_mut().position_on = Some("nothing".to_owned());
    quiet(&mut desk, &mut tabs, LIVE, 2_000);
    sent_nothing(&script);
}

/// The venue gone to read a close's result comes back by itself: no popup.
#[test]
fn a_visit_for_a_result_says_nothing() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    // WDO was left with a result unread, then the venue came back to WIN.
    script.borrow_mut().unread_on = vec!["WDOZ26".to_owned()];
    quiet(&mut desk, &mut tabs, LIVE, 200);
    script.borrow_mut().filled_on = vec!["WDOZ26".to_owned()];
    assert_eq!(
        said(&mut desk, &mut tabs, LIVE, 5_000),
        None,
        "gone to read it"
    );
    assert!(tabs.accounts[&2].broker_routed(), "on WDO");
    script.borrow_mut().filled_on.clear();
    script.borrow_mut().unread_on.clear();
    quiet(&mut desk, &mut tabs, LIVE, 5_100);
    assert!(tabs.accounts[&1].broker_routed(), "back");
    sent_nothing(&script);
}

/// The venue stays with its chart while one that cannot route is on screen,
/// and a lost link keeps the position in view.
#[test]
fn a_replay_on_screen_and_a_lost_link_keep_the_watch() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    tabs.active = 2;
    quiet(&mut desk, &mut tabs, REPLAY, 200);
    tabs.active = 1;
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
    script.borrow_mut().link = Some(LinkState::Lost);
    quiet(&mut desk, &mut tabs, LIVE, 2_000);
    quiet(&mut desk, &mut tabs, LIVE, 2_000 + RECONNECT_GRACE_MS);
    sent_nothing(&script);
}
