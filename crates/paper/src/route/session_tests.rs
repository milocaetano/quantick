//! The route session over a connector double: when the venue is built,
//! what a staged capture shows and what a named call is answered.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use super::*;

/// The tabs as a window hands them to the session: the config and chart
/// facts, a clock the test sets, and the toasts it was told.
struct Host {
    tabs: Tabs,
    source: SourceFacts,
    now_ms: i64,
    toasts: Vec<String>,
}

impl Host {
    fn new(source: SourceFacts) -> Self {
        Self {
            tabs: Tabs::new(),
            source,
            now_ms: 0,
            toasts: Vec::new(),
        }
    }
}

impl AccountsPort for Host {
    fn active_tab(&self) -> u64 {
        self.tabs.active_tab()
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        self.tabs.account(key)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        self.tabs.account_mut(key)
    }
    fn tabs(&self) -> Vec<u64> {
        self.tabs.tabs()
    }
}

impl RouteHost for Host {
    fn source(&self) -> SourceFacts {
        self.source
    }
    fn now_ms(&self) -> i64 {
        self.now_ms
    }
    fn ticket_quantity(&self) -> Option<Decimal> {
        None
    }
    fn toast(&mut self, text: String) {
        self.toasts.push(text);
    }
}

/// What the connector double did, shared with the test.
#[derive(Default)]
struct Wiring {
    built: usize,
    revived: usize,
    revived_for: Option<String>,
    severed: bool,
    script: Option<Rc<RefCell<Script>>>,
}

/// Builds a broker of `mode`, or nothing when `mode` is `None` (the port is
/// taken).
struct Connector {
    mode: Option<TradeMode>,
    link: Option<LinkState>,
    wiring: Rc<RefCell<Wiring>>,
}

impl quantick_trading::BrokerConnector for Connector {
    fn connect(&mut self, _symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        let (venue, script) = broker(self.mode?);
        script.borrow_mut().link = self.link;
        let mut wiring = self.wiring.borrow_mut();
        wiring.built += 1;
        wiring.script = Some(script);
        Some(venue)
    }
    fn sever(&mut self) {
        self.wiring.borrow_mut().severed = true;
    }
    fn revive(&mut self, symbol: &str) {
        let mut wiring = self.wiring.borrow_mut();
        wiring.revived += 1;
        wiring.revived_for = Some(symbol.to_owned());
    }
}

fn session(
    mode: Option<TradeMode>,
    link: Option<LinkState>,
) -> (BrokerSession, Rc<RefCell<Wiring>>) {
    let wiring = Rc::new(RefCell::new(Wiring::default()));
    let connector = Connector {
        mode,
        link,
        wiring: Rc::clone(&wiring),
    };
    (BrokerSession::new(Box::new(connector), false), wiring)
}

#[test]
fn the_list_builds_the_venue_once_and_only_while_broker_routes_are_offered() {
    let (mut session, wiring) = session(Some(TradeMode::Real), None);
    let mut host = Host::new(SourceFacts::default());
    session.press(&mut host, RoutePress::OpenList);
    session.frame(&mut host);
    assert_eq!(wiring.borrow().built, 0, "broker routes are off");
    assert!(session.sheet().is_none());

    host.source = LIVE;
    session.frame(&mut host);
    assert_eq!(
        wiring.borrow().built,
        0,
        "nothing is built until the list opens"
    );
    session.press(&mut host, RoutePress::ToggleList);
    session.press(&mut host, RoutePress::ToggleList);
    session.press(&mut host, RoutePress::OpenList);
    assert_eq!(wiring.borrow().built, 1, "one terminal, one venue");
    let sheet = session.sheet().expect("broker routes are offered");
    assert!(sheet.open);
    assert_eq!(sheet.rows[1].title, "XP · 51234567 · REAL");
}

#[test]
fn the_broker_row_says_connecting_until_the_terminal_names_its_account() {
    let (mut session, _wiring) = session(Some(TradeMode::Real), Some(LinkState::NeverConnected));
    let mut host = Host::new(LIVE);
    session.press(&mut host, RoutePress::OpenList);
    let row = &session.sheet().expect("offered").rows[1];
    assert_eq!(row.hint, "connecting…");
    assert_eq!(row.state, RowState::Off);

    let (mut session, _wiring) = session_without_terminal();
    session.press(&mut host, RoutePress::OpenList);
    let row = &session.sheet().expect("offered").rows[1];
    assert_eq!(row.subs, ["not connected"]);
}

fn session_without_terminal() -> (BrokerSession, Rc<RefCell<Wiring>>) {
    session(None, None)
}

#[test]
fn a_named_demo_request_builds_the_venue_and_arms_for_the_trader_only() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session.frame(&mut host);
    let mut call = RouteCall::new(&mut session, Box::new(Host::new(LIVE)));
    assert_eq!(
        call.request(RouteRequest::new(Route::Demo, Actor::Agent, None)),
        Err(Refusal::AgentCannotArm)
    );
    assert_eq!(
        call.request(RouteRequest::new(Route::Demo, Actor::Trader, None)),
        Ok(())
    );
    let RouteRead {
        sheet,
        route,
        broker_enabled,
        ..
    } = call.read();
    assert_eq!((route, broker_enabled), (Route::Demo, true));
    assert_eq!(sheet.notice.tone, RouteTone::Demo);
    assert_eq!(
        call.write_block(Actor::Agent),
        Some(Refusal::AgentOrdersOff)
    );
    assert_eq!(wiring.borrow().built, 1);
}

/// A host whose capture staged `scene`, over a connector wired to the test.
struct StagedHost(Host, Option<Scene>, Rc<RefCell<Wiring>>);

impl AccountsPort for StagedHost {
    fn active_tab(&self) -> u64 {
        self.0.active_tab()
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        self.0.account(key)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        self.0.account_mut(key)
    }
    fn tabs(&self) -> Vec<u64> {
        self.0.tabs()
    }
}

impl RouteHost for StagedHost {
    fn source(&self) -> SourceFacts {
        self.0.source
    }
    fn now_ms(&self) -> i64 {
        self.0.now_ms
    }
    fn ticket_quantity(&self) -> Option<Decimal> {
        None
    }
    fn toast(&mut self, text: String) {
        self.0.toasts.push(text);
    }
    fn staged(&self) -> Option<Staged> {
        let connector = Connector {
            mode: Some(TradeMode::Real),
            link: None,
            wiring: Rc::clone(&self.2),
        };
        Some((self.1, Some(Box::new(connector))))
    }
}

#[test]
fn a_staged_lost_link_arms_over_a_replay_then_drops_and_disarms() {
    let scene = Scene::parse(Some("lost"), None, None);
    let replay = SourceFacts {
        broker_enabled: true,
        source_routes: false,
        replay: true,
    };
    let (mut session, configured) = session(Some(TradeMode::Demo), None);
    let staged = Rc::new(RefCell::new(Wiring::default()));
    let mut host = StagedHost(Host::new(replay), scene, Rc::clone(&staged));
    session.frame(&mut host);
    assert_eq!(session.sheet().expect("offered").tone, RouteTone::Real);
    assert_eq!(staged.borrow().built, 1, "the staged connector stands in");
    assert_eq!(configured.borrow().built, 0);
    assert!(!staged.borrow().severed);
    session.frame(&mut host);
    assert!(staged.borrow().severed, "armed, the staged link drops");
}

#[test]
fn a_staged_route_stands_in_only_on_the_armed_chart() {
    let scene = Scene::parse(Some("real"), None, None);
    let replay = SourceFacts {
        broker_enabled: true,
        source_routes: false,
        replay: true,
    };
    let (mut session, _configured) = session(Some(TradeMode::Demo), None);
    let staged = Rc::new(RefCell::new(Wiring::default()));
    let mut host = StagedHost(Host::new(replay), scene, Rc::clone(&staged));
    session.frame(&mut host);
    assert_eq!(
        session.read(&host).route,
        Route::Real,
        "armed over the stand-in"
    );
    host.0.tabs.active = 2;
    session.frame(&mut host);
    assert_eq!(
        session.read(&host).route,
        Route::Real,
        "another tab never disarms"
    );
    assert_eq!(
        host.0.tabs.account(2).and_then(PaperAccount::entry_block),
        Some(crate::account::STANDBY_ENTRY_BLOCK),
        "the other tab keeps its own source and stands by"
    );
}

#[test]
fn a_staged_broker_scene_waits_for_a_mark_and_opens_at_whole_points() {
    let wiring = Rc::new(RefCell::new(Wiring::default()));
    let connect = |demo: bool, entry: Decimal| -> Box<dyn quantick_trading::BrokerConnector> {
        assert!(demo);
        assert_eq!(entry, Decimal::from(125_431));
        let (mode, link) = (Some(TradeMode::Demo), None);
        Box::new(Connector {
            mode,
            link,
            wiring: Rc::clone(&wiring),
        })
    };
    let list = [None, Some("1"), None];
    let (scene, connector) = Scene::stage(list, None, |_, _| unreachable!()).expect("no broker");
    assert!(scene.is_some_and(|scene| scene.list) && connector.is_none());
    let demo = [Some("demo"), None, None];
    assert!(Scene::stage(demo, None, |_, _| unreachable!()).is_none());
    let mark = Some(Decimal::new(1_254_306, 1));
    let (scene, connector) = Scene::stage(demo, mark, connect).expect("a mark");
    assert!(scene.is_some_and(|scene| scene.demo()) && connector.is_some());
}

#[test]
fn a_lost_link_takes_the_status_cell_while_its_account_is_shown() {
    let scene = Scene::parse(Some("real"), None, None);
    let (mut session, _configured) = session(Some(TradeMode::Demo), None);
    let staged = Rc::new(RefCell::new(Wiring::default()));
    let mut host = StagedHost(Host::new(LIVE), scene, Rc::clone(&staged));
    session.frame(&mut host);
    assert_eq!(session.status_cell(), None, "the link is up");
    go_long(host.0.tabs.active());
    let script = staged.borrow().script.clone().expect("built");
    script.borrow_mut().link = Some(LinkState::Lost);
    let lost = VenueEvent::Notice(VenueNotice::LinkLost);
    script.borrow_mut().said.push(lost);
    host.0.now_ms = 3_000;
    session.frame(&mut host);
    let status = session.sheet().and_then(|sheet| sheet.status.clone());
    assert!(status.is_some(), "the shown account says its link is down");
    let cell = status.map(|status| (status, std::cmp::Ordering::Less));
    assert_eq!(session.status_cell(), cell);
}

#[test]
fn an_agent_disarms_only_by_leaving_at_the_broker_unless_allowed() {
    for allow in [false, true] {
        let wiring = Rc::new(RefCell::new(Wiring::default()));
        let connector = Connector {
            mode: Some(TradeMode::Demo),
            link: None,
            wiring: Rc::clone(&wiring),
        };
        let mut session = BrokerSession::new(Box::new(connector), allow);
        let mut host = Host::new(LIVE);
        session
            .request(
                &mut host,
                RouteRequest::new(Route::Demo, Actor::Trader, None),
            )
            .expect("DEMO arms for the trader");
        go_long(host.tabs.active());
        let flatten = RouteRequest::new(Route::Sim, Actor::Agent, Some(Leave::FlattenFirst));
        let answer = session.request(&mut host, flatten);
        if allow {
            assert_eq!(answer, Ok(()));
            continue;
        }
        assert_eq!(answer, Err(Refusal::AgentOrdersOff));
        assert_eq!(session.read(&host).route, Route::Demo, "still armed");
        host.tabs.active().on_trade(&print(2, 101));
        assert!(
            host.tabs.active().venue().position().is_some(),
            "no agent flattened the broker"
        );
        let leave = RouteRequest::new(Route::Sim, Actor::Agent, Some(Leave::LeaveAtBroker));
        assert_eq!(session.request(&mut host, leave), Ok(()));
        assert_eq!(session.read(&host).route, Route::Sim);
    }
}
#[test]
fn a_broker_request_after_the_link_is_lost_revives_what_runs_beside_the_venue() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session
        .request(
            &mut host,
            RouteRequest::new(Route::Demo, Actor::Trader, None),
        )
        .expect("DEMO arms for the trader");
    session.press(&mut host, RoutePress::OpenList);
    assert_eq!(wiring.borrow().revived, 0, "a live link needs nothing");

    // The bridge process died: the route reconnects, reviving it on its own
    // at most every REVIVE_EVERY_MS, and disarms once the grace is over.
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().link = Some(LinkState::Lost);
    session.frame(&mut host);
    assert_eq!(session.read(&host).route, Route::Demo, "reconnecting");
    assert_eq!(wiring.borrow().revived, 1, "revived at once");
    host.now_ms = session::REVIVE_EVERY_MS - 1;
    session.frame(&mut host);
    assert_eq!(wiring.borrow().revived, 1, "not every frame");
    host.now_ms = session::REVIVE_EVERY_MS;
    session.frame(&mut host);
    assert_eq!(wiring.borrow().revived, 2);
    host.now_ms = RECONNECT_GRACE_MS;
    session.frame(&mut host);
    assert_eq!(session.read(&host).route, Route::Sim);
    assert_eq!(
        wiring.borrow().revived,
        2,
        "a disarmed route stops reviving"
    );

    assert_eq!(
        session.request(
            &mut host,
            RouteRequest::new(Route::Demo, Actor::Trader, None)
        ),
        Err(Refusal::LinkDown),
        "not until the new bridge says hello"
    );
    assert_eq!(wiring.borrow().revived, 3, "the request relaunches it");
    session.press(&mut host, RoutePress::OpenList);
    assert_eq!(wiring.borrow().revived, 4, "so does opening the list");
    assert_eq!(wiring.borrow().built, 1, "the same venue, waiting");
}

#[test]
fn a_reconnecting_route_revives_for_the_chart_its_venue_sits_in() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session
        .request(
            &mut host,
            RouteRequest::new(Route::Demo, Actor::Trader, None),
        )
        .expect("DEMO arms for the trader");
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().link = Some(LinkState::Lost);
    session.frame(&mut host);
    assert_eq!(wiring.borrow().revived_for.as_deref(), Some("WINZ26"));
    // The trader switches to a tab with no chart: the venue is unattached
    // until a chart takes it again, and nothing names a symbol to relaunch.
    host.tabs.active = 3;
    host.now_ms = session::REVIVE_EVERY_MS;
    session.frame(&mut host);
    assert_eq!(wiring.borrow().revived, 1, "no chart, no relaunch");
}

#[test]
fn a_trip_latches_every_simulator_and_the_broker_armed_on_another_chart_and_only_the_trader_clears_it()
 {
    let (mut session, _wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    host.tabs.active = 2;
    host.source.source_routes = false;
    session.frame(&mut host);
    assert!(
        host.tabs.accounts[&2].broker().is_none(),
        "the venue waits at home"
    );

    session
        .kill(&mut host, true, Actor::Agent)
        .expect("an agent may trip it");
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.simulators_halted);
    assert!(host.tabs.accounts.values().all(PaperAccount::sim_halted));
    assert!(
        kill.broker.expect("built").halted,
        "latched at home, on the other chart"
    );

    let refused = session.kill(&mut host, false, Actor::Agent);
    assert_eq!(refused, Err(Refusal::AgentCannotClearKill));
    assert!(session.read(&host).kill.tripped);
    session
        .kill(&mut host, false, Actor::Trader)
        .expect("the trader clears it");
    let kill = session.read(&host).kill;
    assert!(!kill.tripped && !kill.simulators_halted);
    assert!(!kill.broker.expect("built").halted);
}

#[test]
fn the_route_block_counts_the_mismatches_and_its_press_acks_the_revision_shown() {
    use quantick_trading::reconcile::{Mismatch, MismatchKind, OrderLine, SymbolSummary};
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    let print = quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    host.tabs.active().on_trade(&print);
    let order = OrderLine {
        ticket: 777,
        side: quantick_engine::Side::Sell,
        volume: Decimal::ONE,
        price: Decimal::from(110),
    };
    let unknown = Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket: Some(777),
        kind: MismatchKind::OrderUnknown(order),
    };
    let elsewhere = Mismatch {
        symbol: "WDOZ26".to_owned(),
        ticket: None,
        kind: MismatchKind::ExposureElsewhere(SymbolSummary::default()),
    };
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().reconcile.mismatches = vec![unknown, elsewhere];
    script.borrow_mut().reconcile.revision = 3;
    session.frame(&mut host);
    let (line, ack) = session
        .sheet()
        .and_then(|s| s.reconcile.clone())
        .expect("shown");
    let shown = "broker and book disagree (1): order 777 unknown to the book: sell 1 @ 110";
    assert_eq!(line, shown, "the blocking one, counted alone, in words");
    assert_eq!(ack, Some(3));
    session.press(&mut host, RoutePress::AckReconcile(2));
    assert!(
        script.borrow().reconcile.acked.is_empty(),
        "a stale press acks nothing"
    );
    session.frame(&mut host);
    let refused = "DEMO: the mismatches changed since they were shown";
    assert_eq!(host.toasts.last().map(String::as_str), Some(refused));
    session.press(&mut host, RoutePress::AckReconcile(3));
    assert_eq!(
        script.borrow().reconcile.acked.len(),
        1,
        "acked through the venue, own exposure elsewhere never"
    );
    let own = session.sheet().and_then(|s| s.reconcile.clone());
    let elsewhere = "own exposure on WDOZ26: net 0".to_owned();
    assert_eq!(
        own,
        Some((elsewhere, None)),
        "shown, nothing to acknowledge"
    );
}

#[test]
fn a_session_tripped_at_start_latches_every_simulator_on_its_first_frame() {
    let (session, _wiring) = session(None, None);
    let mut session = session.tripped(true);
    let mut host = Host::new(SourceFacts::default());
    session.frame(&mut host);
    assert!(host.tabs.accounts.values().all(PaperAccount::sim_halted));
    assert_eq!(
        session.read(&host).kill.broker,
        None,
        "no venue is built for it"
    );
}

#[test]
fn a_trip_builds_the_broker_venue_to_latch_it_and_a_route_armed_after_takes_no_entry() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    assert_eq!(wiring.borrow().built, 1, "the bridge must hear of it");
    let kill = session.read(&host).kill;
    assert!(kill.broker.expect("the loose venue").halted);
    assert!(!kill.broker_unreached);
    assert!(kill.day_lock_pending, "no lock here: said, not swallowed");
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    let sent = host
        .tabs
        .active()
        .place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    assert_eq!(sent, [VenueEvent::Rejected(RejectReason::KillHalted)]);
}

#[test]
fn a_venue_built_after_the_trip_is_latched_on_the_next_frame() {
    let (mut session, _wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(SourceFacts::default());
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    assert_eq!(
        session.read(&host).kill.broker,
        None,
        "broker routes are off"
    );
    host.source = LIVE;
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    session.frame(&mut host);
    assert!(session.read(&host).kill.broker.expect("built since").halted);
    let sent = host
        .tabs
        .active()
        .place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    assert_eq!(sent, [VenueEvent::Rejected(RejectReason::KillHalted)]);
}

#[test]
fn a_trip_no_bridge_could_hear_says_so() {
    let (mut session, _wiring) = session_without_terminal();
    let mut host = Host::new(LIVE);
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.broker_unreached && kill.broker.is_none());
}

#[test]
fn a_trip_locks_the_day_through_the_lock_its_charts_share() {
    use crate::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
    let (mut session, _wiring) = session(None, None);
    let mut host = Host::new(SourceFacts::default());
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    host.tabs.active().set_trading_lock(lock.clone());
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    assert!(
        session.read(&host).kill.day_lock_pending,
        "no date told yet"
    );
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 3);
    lock.tell(0, date, ClockTime::hm(9, 0));
    session
        .kill(&mut host, false, Actor::Trader)
        .expect("cleared");
    session.frame(&mut host);
    assert!(!session.read(&host).kill.day_lock_pending);
    assert!(
        lock.take_changed().expect("saved").killed,
        "a clear lifts none of it"
    );
}
