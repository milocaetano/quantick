//! Changing the broker: every reason the venue is not provably flat, what may
//! be left, and one day limit over both venues.

use quantick_trading::reconcile::{Mismatch, MismatchKind};

use super::*;
use crate::trading_lock::{Answer, ClockTime, LockHandle, LockRules, TradingLock};

type Built = (BrokerSession, Host, Rc<RefCell<Wiring>>);

/// A session beside another granted venue, its venue built and read.
fn beside() -> Built {
    let (session, wiring) = session(Some(TradeMode::Real), None);
    let mut session = session.beside("example-broker".to_owned(), Some("MetaTrader 5".to_owned()));
    let mut host = Host::new(LIVE);
    session.press(&mut host, RoutePress::OpenList);
    session.frame(&mut host);
    (session, host, wiring)
}

fn script(wiring: &Rc<RefCell<Wiring>>) -> Rc<RefCell<Script>> {
    wiring.borrow().script.clone().expect("built")
}

fn arm(session: &mut BrokerSession, host: &mut Host) {
    session.press(host, RoutePress::HoldStart);
    host.now_ms += HOLD_TO_ARM_MS;
    session.press(host, RoutePress::HoldStill);
    session.frame(host);
    assert_eq!(session.read(host).route, Route::Real);
}

fn to_sim(session: &mut BrokerSession, host: &mut Host, leave: Option<Leave>) {
    let request = RouteRequest::new(Route::Sim, Actor::Trader, leave);
    session.request(host, request).expect("back to Simulated");
    session.frame(host);
}

/// The row pressed; answers whether the change went ahead.
fn change(session: &mut BrokerSession, host: &mut Host) -> bool {
    session.frame(host);
    session.press(host, RoutePress::SwitchBroker);
    session.switched()
}

fn mismatch(kind: MismatchKind) -> Vec<Mismatch> {
    vec![Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket: None,
        kind,
    }]
}

/// A position left at the broker while the route is back on Simulated.
fn parked_long(session: &mut BrokerSession, host: &mut Host) {
    arm(session, host);
    go_long(host.tabs.active());
    to_sim(session, host, Some(Leave::LeaveAtBroker));
}

#[test]
fn each_thing_that_keeps_the_venue_from_being_flat_refuses_the_change() {
    type Make = fn(&mut BrokerSession, &mut Host, &Rc<RefCell<Script>>);
    let cases: [(&str, Make); 13] = [
        ("go back to Simulated first", |session, host, _| {
            arm(session, host);
        }),
        ("the kill switch is on", |session, host, _| {
            session.kill(host, true, Actor::Trader).expect("trips");
        }),
        ("not locked the day yet", |session, host, _| {
            session.kill(host, true, Actor::Trader).expect("trips");
            session.kill(host, false, Actor::Trader).expect("clears");
        }),
        ("a close is still on its way", |_, _, script| {
            script.borrow_mut().exit_waits = true;
        }),
        ("an order may be live", |_, _, script| {
            let doubt = MismatchKind::OrderInDoubt {
                tag: "q1".to_owned(),
                side: Side::Buy,
                volume: Decimal::ONE,
                price: None,
            };
            script.borrow_mut().reconcile.mismatches = mismatch(doubt);
        }),
        ("the broker and the book disagree", |_, _, script| {
            let apart = MismatchKind::PositionUnbooked {
                broker: Decimal::ONE,
            };
            script.borrow_mut().reconcile.mismatches = mismatch(apart);
        }),
        ("on another symbol", |_, _, script| {
            script.borrow_mut().kill.open_elsewhere = true;
        }),
        ("has not said yet what is open", |_, _, script| {
            script.borrow_mut().unread = true;
        }),
        ("has not said yet what is open", |_, _, script| {
            script.borrow_mut().reconcile.account_unread = true;
        }),
        ("cannot say what is open", |_, _, script| {
            script.borrow_mut().position_unknown = true;
        }),
        ("a result not read yet", |_, _, script| {
            script.borrow_mut().unread_on = vec!["WINZ26".to_owned()];
        }),
        ("open at the broker", |session, host, _| {
            parked_long(session, host);
        }),
        // A lost link is judged by what was read last.
        ("open at the broker", |session, host, script| {
            parked_long(session, host);
            script.borrow_mut().link = Some(LinkState::Lost);
        }),
    ];
    for (why, make) in cases {
        let (mut session, mut host, wiring) = beside();
        make(&mut session, &mut host, &script(&wiring));
        assert!(!change(&mut session, &mut host), "{why}");
        let toast = host.toasts.last().cloned().unwrap_or_default();
        assert!(
            toast.starts_with("Cannot change broker: "),
            "{why}: {toast}"
        );
        assert!(toast.contains(why), "{why}: {toast}");
        assert_eq!(wiring.borrow().ending, 0, "{why}: nothing is ended");
    }
}

#[test]
fn a_flat_venue_may_be_left_read_or_never_connected() {
    for link in [LinkState::Up, LinkState::Lost, LinkState::NeverConnected] {
        let (mut session, mut host, wiring) = beside();
        script(&wiring).borrow_mut().link = Some(link);
        host.now_ms += 10_000;
        assert!(change(&mut session, &mut host), "{link:?}");
        assert!(!session.has_venue(), "{link:?}");
    }
}

/// Closing the chart that holds the venue forgets the venue, not the position.
#[test]
fn a_chart_closed_over_a_position_keeps_the_broker_until_it_is_read_flat() {
    let (mut session, mut host, wiring) = beside();
    parked_long(&mut session, &mut host);
    to_sim(&mut session, &mut host, None);
    host.tabs.active = 2;
    host.tabs.accounts.remove(&1);
    session.frame(&mut host);
    wiring.borrow_mut().silent = true;
    assert!(!change(&mut session, &mut host), "asked for by the press");
    host.now_ms += 10_000;
    assert!(
        !change(&mut session, &mut host),
        "a venue that read nothing"
    );
    assert_eq!(wiring.borrow().built, 2);
    let toast = host.toasts.last().cloned().unwrap_or_default();
    assert!(toast.contains("was not read closed"), "{toast}");
}

#[test]
fn a_venue_still_connecting_is_left_only_after_the_wait() {
    for link in [LinkState::NeverConnected, LinkState::Lost] {
        let (mut session, mut host, wiring) = beside();
        let script = script(&wiring);
        script.borrow_mut().link = Some(link);
        script.borrow_mut().silent = true;
        script.borrow_mut().state_reads = 0;
        assert!(!change(&mut session, &mut host), "{link:?} at once");
        let toast = host.toasts.last().cloned().unwrap_or_default();
        assert!(toast.contains("has not said yet"), "{toast}");
        host.now_ms += 10_000;
        session.frame(&mut host);
        let rows = &session.sheet().expect("offered").rows;
        let row = rows.iter().find(|row| row.title == "MetaTrader 5");
        let said = row.expect("listed").subs.join(" ");
        assert!(said.contains("example-broker was not read"), "{said}");
        assert!(change(&mut session, &mut host), "{link:?} after the wait");
    }
}

#[test]
fn the_change_waits_for_what_runs_and_starts_nothing_meanwhile() {
    let (mut session, mut host, wiring) = beside();
    wiring.borrow_mut().running = true;
    assert!(!change(&mut session, &mut host));
    session.press(&mut host, RoutePress::OpenList);
    session.frame(&mut host);
    assert_eq!((wiring.borrow().built, wiring.borrow().ending), (1, 1));
    wiring.borrow_mut().running = false;
    assert!(session.switched());
}

#[test]
fn both_venues_count_into_one_day_limit_once_each() {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(15);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    let lock = LockHandle::new(TradingLock::new(rules, None));
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 30);
    lock.tell(0, date, ClockTime::hm(9, 0));
    let lose_ten = |session: &mut BrokerSession, host: &mut Host| {
        arm(session, host);
        let account = host.tabs.active();
        go_long(account);
        account.on_trade(&print(2, 90));
        account.close_position();
        account.on_trade(&print(3, 90));
        to_sim(session, host, None);
    };
    let locked = |session: &mut BrokerSession, host: &mut Host| {
        arm(session, host);
        let standing = host.tabs.active().lock_standing();
        to_sim(session, host, None);
        matches!(standing, Answer::Refuse(_))
    };

    let (mut first, mut host, _wiring) = beside();
    for key in [1, 2] {
        let account = host.tabs.account_mut(key).expect("a tab");
        account.set_trading_lock(lock.clone());
    }
    lose_ten(&mut first, &mut host);
    assert!(change(&mut first, &mut host), "{:?}", host.toasts);
    let (next, _wiring) = session(Some(TradeMode::Real), None);
    let mut next = next.beside("MetaTrader 5".to_owned(), Some("example-broker".to_owned()));
    next.carry(first);
    next.frame(&mut host);
    assert!(!locked(&mut next, &mut host), "10 lost, not counted twice");
    lose_ten(&mut next, &mut host);
    assert!(locked(&mut next, &mut host), "20 lost, none dropped");
}
