//! When a broker position leaves the lock's watch, and when it comes back.
//! Tab 1 is on WINZ26 with the position, tab 2 on WDOZ26.

use super::*;
use crate::route::UnwatchedNotice;

const REPLAY: SourceFacts = SourceFacts {
    source_routes: false,
    replay: true,
    ..LIVE
};

/// Long 1 WINZ26 on `mode`, watched.
fn long_on_win(mode: TradeMode) -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let (mut desk, mut tabs, script) = armed(mode);
    let _ = (tabs.accounts.get_mut(&2).expect("tab 2")).set_symbol("WDOZ26");
    go_long(tabs.active());
    script.borrow_mut().position_on = Some("WINZ26".to_owned());
    script.borrow_mut().writes = 0;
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

#[test]
fn another_tab_or_asset_leaves_the_position_unwatched_until_it_is_back() {
    for by_tab in [true, false] {
        let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
        let go = |tabs: &mut Tabs, away: bool| {
            if by_tab {
                tabs.active = if away { 2 } else { 1 };
            } else {
                let symbol = if away { "WDOZ26" } else { "WINZ26" };
                let _ = tabs.active().set_symbol(symbol);
            }
        };
        go(&mut tabs, true);
        let notice = said(&mut desk, &mut tabs, LIVE, 200).expect("said at once");
        assert_eq!(notice.title, "REAL: the lock no longer watches WINZ26");
        for part in [
            "last known LONG 1",
            "moved to another asset",
            "will not close it",
            "Stops already at the broker stay there",
            "put that asset on screen",
        ] {
            assert!(notice.message.contains(part), "{}", notice.message);
        }
        assert_eq!(notice.positions.len(), 1);
        quiet(&mut desk, &mut tabs, LIVE, 300);

        go(&mut tabs, false);
        gone(said(&mut desk, &mut tabs, LIVE, 1_000));
        go(&mut tabs, true);
        let again = said(&mut desk, &mut tabs, LIVE, 1_100).expect("left again");
        assert_eq!(again.positions, notice.positions, "the same position");
        assert_eq!(script.borrow().writes, 0, "it sends nothing");
    }
}

#[test]
fn a_position_closed_meanwhile_is_taken_away_once_that_is_read() {
    let (mut desk, mut tabs, script) = long_on_win(TradeMode::Real);
    tabs.active = 2;
    assert!(said(&mut desk, &mut tabs, LIVE, 200).is_some());
    // Closed in the terminal; back on WIN, nothing is read at first.
    script.borrow_mut().position_on = Some("nothing".to_owned());
    script.borrow_mut().silent = true;
    tabs.active = 1;
    quiet(&mut desk, &mut tabs, LIVE, 300);
    script.borrow_mut().silent = false;
    gone(said(&mut desk, &mut tabs, LIVE, 1_000));
    assert_eq!(script.borrow().writes, 0, "it sends nothing");
}

#[test]
fn a_logout_says_its_own_reason_and_what_the_route_does_after_it() {
    for back_in_time in [true, false] {
        let (mut desk, mut tabs, script) = long_on_win(TradeMode::Demo);
        script.borrow_mut().logged_out = true;
        let notice = said(&mut desk, &mut tabs, LIVE, 5_000).expect("said at once");
        assert_eq!(notice.title, "DEMO: the lock no longer watches WINZ26");
        assert!(notice.message.contains("the terminal is logged out"));
        let toast = desk.take_toast().unwrap_or_default();
        assert!(toast.contains("the terminal is logged out"), "{toast}");
        quiet(&mut desk, &mut tabs, LIVE, 5_100);
        if back_in_time {
            script.borrow_mut().logged_out = false;
            gone(said(&mut desk, &mut tabs, LIVE, 9_000));
            quiet(&mut desk, &mut tabs, LIVE, 9_100);
            continue;
        }
        let after = 5_000 + RECONNECT_GRACE_MS;
        let fallen = said(&mut desk, &mut tabs, LIVE, after).expect("its reason changed");
        assert_eq!(fallen.positions, notice.positions, "the same position");
        assert!(fallen.message.contains("went back to Simulated"));
        assert_eq!(desk.route().last_disarm(), Some((Disarm::LoggedOut, 5_000)));
        let toast = desk.take_toast().unwrap_or_default();
        assert!(toast.contains("the terminal is logged out"), "{toast}");

        // Logged in again: still unwatched, until the account is selected.
        script.borrow_mut().logged_out = false;
        quiet(&mut desk, &mut tabs, LIVE, after + 100);
        desk.request(
            &mut tabs,
            LIVE,
            RouteRequest::new(Route::Demo, Actor::Trader, None),
        )
        .expect("DEMO arms again");
        gone(said(&mut desk, &mut tabs, LIVE, after + 1_000));
        assert_eq!(script.borrow().writes, 0, "it sends nothing");
    }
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
    let leave = RouteRequest::new(Route::Sim, Actor::Trader, Some(Leave::LeaveAtBroker));
    desk.request(&mut tabs, LIVE, leave).expect("left there");
    quiet(&mut desk, &mut tabs, LIVE, 200);
    tabs.active = 2;
    quiet(&mut desk, &mut tabs, LIVE, 1_000);
    script.borrow_mut().position_on = Some("nothing".to_owned());
    quiet(&mut desk, &mut tabs, LIVE, 2_000);
    assert_eq!(script.borrow().writes, 0, "it sends nothing");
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
    assert_eq!(script.borrow().writes, 0, "it sends nothing");
}
