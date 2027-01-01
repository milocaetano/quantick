//! The route session over a connector double: when the venue is built,
//! what a staged capture shows and what a named call is answered.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use quantick_trading::broker::HaltedAccount;

use super::*;

#[path = "clear_hold_tests.rs"]
mod clear_hold_tests;
#[path = "kept_halt_tests.rs"]
mod kept_halt_tests;
#[path = "switch_tests.rs"]
mod switch_tests;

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
    by_hand: usize,
    ending: usize,
    running: bool,
    trouble: Option<String>,
    /// The next venue built never hears its broker.
    silent: bool,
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
        let mut wiring = self.wiring.borrow_mut();
        let silent = wiring.silent.then_some(LinkState::NeverConnected);
        script.borrow_mut().link = silent.or(self.link);
        wiring.built += 1;
        wiring.script = Some(script);
        Some(venue)
    }
    fn sever(&mut self) {
        self.wiring.borrow_mut().severed = true;
    }
    fn begin_end(&mut self) {
        self.wiring.borrow_mut().ending += 1;
    }
    fn has_ended(&mut self) -> bool {
        !self.wiring.borrow().running
    }
    fn revive(&mut self, symbol: &str) {
        let mut wiring = self.wiring.borrow_mut();
        wiring.revived += 1;
        wiring.revived_for = Some(symbol.to_owned());
    }
    fn revive_by_hand(&mut self, _symbol: &str) {
        self.wiring.borrow_mut().by_hand += 1;
    }
    fn trouble(&self) -> Option<String> {
        self.wiring.borrow().trouble.clone()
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
        Some(STANDBY_ENTRY_BLOCK),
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
    // One press acknowledges them all, so every order in doubt is named.
    let doubt = |tag: &str, price| Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket: None,
        kind: MismatchKind::OrderInDoubt {
            tag: tag.to_owned(),
            side: quantick_engine::Side::Buy,
            volume: Decimal::from(2),
            price,
        },
    };
    let both = [doubt("q-1", None), doubt("q-2", Some(Decimal::from(90)))];
    let mismatches = script.borrow().reconcile.mismatches.clone();
    script.borrow_mut().reconcile.mismatches = [&both[..], &mismatches[..]].concat();
    session.frame(&mut host);
    let named = session.sheet().and_then(|s| s.reconcile.clone());
    let line = format!(
        "order may be live: buy 2 WINZ26 at market - check the terminal (comment q-1); \
         order may be live: buy 2 WINZ26 @ 90 - check the terminal (comment q-2); {shown}"
    );
    assert_eq!(named, Some((line, Some(3))));
    script.borrow_mut().reconcile.mismatches = mismatches;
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

/// With no price printed, on the chart that holds the broker or on none, the
/// trader clears an order in doubt and an agent never does.
#[test]
fn only_the_trader_clears_an_order_in_doubt_and_always_can() {
    use quantick_trading::reconcile::{Mismatch, MismatchKind};
    for held in [true, false] {
        let (mut session, wiring) = session(Some(TradeMode::Demo), None);
        let mut host = Host::new(LIVE);
        let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
        session.request(&mut host, demo).expect("DEMO arms");
        session.frame(&mut host);
        if !held {
            let sim = RouteRequest::new(Route::Sim, Actor::Trader, None);
            session.request(&mut host, sim).expect("nothing is open");
            session.frame(&mut host);
        }
        let attached = |host: &Host| host.tabs.accounts.values().any(|a| a.broker().is_some());
        assert_eq!(attached(&host), held);
        let script = wiring.borrow().script.clone().expect("built");
        script.borrow_mut().reconcile.mismatches = vec![Mismatch {
            symbol: "WINZ26".to_owned(),
            ticket: None,
            kind: MismatchKind::OrderInDoubt {
                tag: "q-1".to_owned(),
                side: quantick_engine::Side::Buy,
                volume: Decimal::ONE,
                price: None,
            },
        }];
        let doubts = || script.borrow().reconcile.unacked().count();
        let refused =
            RouteCall::new(&mut session, Box::new(Host::new(LIVE))).ack_reconcile(Actor::Agent, 0);
        assert_eq!(refused, Err(Refusal::AgentCannotAckReconcile));
        assert_eq!(doubts(), 1, "still in doubt");
        session.press(&mut host, RoutePress::AckReconcile(0));
        assert_eq!(doubts(), 0);
        session.frame(&mut host);
        let not_recorded = "order in doubt cleared - not recorded, no chart holds the broker now";
        let said = host.toasts.iter().any(|toast| toast == not_recorded);
        assert_eq!(said, !held, "{:?}", host.toasts);
    }
}

/// `session` as the next run opens it: with the halt file an earlier one left.
fn restarted(session: BrokerSession) -> (BrokerSession, ScratchDir, std::path::PathBuf) {
    let dir = ScratchDir::new("halt-file");
    let file = dir.path().join("kill-switch.halt");
    std::fs::write(&file, "halted\n").expect("written");
    (session.halt_file(Some(file.clone())), dir, file)
}

#[test]
fn a_session_tripped_at_start_latches_every_simulator_on_its_first_frame() {
    let (session, _wiring) = session(None, None);
    let (mut session, _dir, _file) = restarted(session);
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
    // Entries stay refused, so the window goes on saying why.
    let said = |host: &Host| {
        let view = &host.tabs.accounts[&host.active_tab()];
        session.kill_notice(view, &[view])
    };
    let notice = said(&host).expect("for the rest of the day");
    assert_eq!(notice.state, KillState::Today);
    let words = "kill switch tripped today · no entries until tomorrow";
    assert_eq!(notice.status, words);
    let next = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 4);
    lock.tell(86_400_000, next, ClockTime::hm(9, 0));
    assert_eq!(said(&host), None, "the next session trades again");
}

/// With only a recording open the live day is the one a trip locks; once the
/// switch is off the recording's simulator is free, and no word says it is not.
#[test]
fn a_trip_beside_a_recording_locks_the_live_day() {
    use crate::report::SessionSource;
    use crate::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
    let (mut session, _wiring) = session(None, None);
    let mut host = Host::new(SourceFacts::default());
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 3);
    lock.tell(0, date, ClockTime::hm(9, 0));
    for chart in host.tabs.accounts.values_mut() {
        chart.set_session_source(SessionSource::Replay);
        chart.set_trading_lock(lock.clone());
    }
    (session.kill(&mut host, true, Actor::Trader)).expect("tripped");
    assert!(!session.read(&host).kill.day_lock_pending);
    assert!(lock.tripped_today());
    let said = |session: &BrokerSession, host: &Host| {
        let view = &host.tabs.accounts[&host.active_tab()];
        session.kill_notice(view, &[view])
    };
    let row = said(&session, &host).and_then(|on| on.row).expect("held");
    assert!(
        row.subs.iter().any(|sub| sub.contains("stay locked")),
        "{row:?}"
    );
    (session.kill(&mut host, false, Actor::Trader)).expect("cleared");
    assert_eq!(said(&session, &host), None);
}

/// A venue that judges charts itself, whatever their feed says.
struct Judging(Connector, Rc<RefCell<Option<&'static str>>>);

impl quantick_trading::BrokerConnector for Judging {
    fn label(&self) -> &'static str {
        "Fake Venue"
    }
    fn route_block(&self, chart: quantick_trading::broker::ChartRoute<'_>) -> Option<&'static str> {
        assert_eq!(chart.symbol, "WINZ26", "asked about the active chart");
        *self.1.borrow()
    }
    fn connect(&mut self, symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        self.0.connect(symbol)
    }
}

#[test]
fn the_venue_judges_the_chart_over_its_feed_and_its_sentence_is_shown_verbatim() {
    const EXPIRED: &str = "WING27 is past its `until` date";
    let block = Rc::new(RefCell::new(Some(EXPIRED)));
    let judging = |mode, link| {
        let wiring = Rc::default();
        Judging(Connector { mode, link, wiring }, Rc::clone(&block))
    };
    let mut host = Host::new(LIVE);
    let mut session = BrokerSession::new(Box::new(judging(None, None)), false);
    session.press(&mut host, RoutePress::OpenList);
    let sheet = session.sheet().expect("offered");
    assert_eq!(sheet.rows[1].title, "Fake Venue");
    assert_eq!(sheet.footer.as_deref(), Some(EXPIRED), "no venue built yet");

    let mut session = BrokerSession::new(Box::new(judging(Some(TradeMode::Real), None)), false);
    session.press(&mut host, RoutePress::OpenList);
    let sheet = session.sheet().expect("offered");
    assert!(sheet.locked);
    assert_eq!(sheet.rows[1].gesture, RowGesture::None);
    assert_eq!(sheet.footer.as_deref(), Some(EXPIRED));
    let hold = |session: &mut BrokerSession, host: &mut Host| {
        session.press(host, RoutePress::HoldStart);
        host.now_ms += HOLD_TO_ARM_MS;
        session.press(host, RoutePress::HoldStill);
        session.frame(host);
        session.read(host).route
    };
    assert_eq!(hold(&mut session, &mut host), Route::Sim);
    let refused = format!("SIM: {EXPIRED}");
    assert_eq!(host.toasts.last(), Some(&refused));
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    let refusal = session.request(&mut host, demo).expect_err("blocked");
    assert_eq!(refusal, Refusal::VenueCannotRoute(EXPIRED));
    assert_eq!(refusal.code(), "route.source_cannot_route");

    // A feed that routes nothing, and a venue that takes the chart anyway.
    host.source.source_routes = false;
    *block.borrow_mut() = None;
    assert_eq!(hold(&mut session, &mut host), Route::Real);
    assert!(!session.sheet().expect("offered").locked);
    *block.borrow_mut() = Some(EXPIRED);
    session.frame(&mut host);
    assert_eq!(session.read(&host).route, Route::Sim);
    let disarmed = format!("REAL: {EXPIRED} - disarmed, orders now go to Simulated");
    assert_eq!(host.toasts.last(), Some(&disarmed));
}

#[test]
fn an_agents_broker_request_starts_nothing_and_the_traders_still_connects() {
    for route in [Route::Demo, Route::Real] {
        let (mut session, wiring) = session(Some(TradeMode::Demo), Some(LinkState::Lost));
        let mut host = Host::new(LIVE);
        let by = |actor| RouteRequest::new(route, actor, None);
        let refused = Err(Refusal::AgentCannotArm);
        assert_eq!(session.request(&mut host, by(Actor::Agent)), refused);
        assert!(!session.has_venue());
        assert_eq!(wiring.borrow().built, 0, "{route:?}: no connect");

        let _ = session.request(&mut host, by(Actor::Trader));
        assert!(session.has_venue());
        assert_eq!(wiring.borrow().built, 1, "{route:?}: the trader's connects");
        assert_eq!(session.request(&mut host, by(Actor::Agent)), refused);
        assert_eq!(wiring.borrow().revived, 0, "{route:?}: no revive");
    }
}

/// A halt file from an earlier run is not a press: the venue is told so, and
/// the account that logs in is not taken for the one halted.
#[test]
fn a_venue_built_under_an_earlier_runs_halt_holds_it_and_a_press_is_a_press() {
    for pressed in [false, true] {
        let (session, wiring) = session(Some(TradeMode::Demo), None);
        let (mut session, _dir, file) = restarted(session);
        let mut host = Host::new(LIVE);
        if pressed {
            std::fs::remove_file(file).expect("removed");
            session = session.halt_file(None);
            session
                .kill(&mut host, true, Actor::Trader)
                .expect("tripped");
        }
        // Nobody opens the list: the switch alone connects.
        session.frame(&mut host);
        assert_eq!(session.read(&host).route, Route::Sim, "and arms nothing");
        let script = wiring.borrow().script.clone().expect("built");
        let kept = (!pressed).then(Vec::new);
        assert_eq!(script.borrow().halt_kept, kept);
        assert!(session.read(&host).kill.broker.expect("built").halted);
    }
}

/// The press named its account. What holds it afterwards presses nothing: not
/// a refused clear, nor a venue built again after its chart closed.
#[test]
fn a_standing_halt_is_never_pressed_again_by_the_session() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    let script = wiring.borrow().script.clone().expect("built");
    let first = HaltedAccount {
        login: 7,
        server: "Broker-1".into(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    };
    script.borrow_mut().halted_on = vec![first.clone()];
    script.borrow_mut().refuses_resume = true;
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    assert_eq!(script.borrow().halts, 1);
    let refused = session.kill(&mut host, false, Actor::Trader);
    assert_eq!(refused, Err(Refusal::LinkDown));
    session.frame(&mut host);
    assert_eq!(script.borrow().halts, 1, "a refused clear is no press");
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.simulators_halted);

    host.tabs.accounts.remove(&1);
    host.tabs.active = 2;
    session.frame(&mut host);
    session.press(&mut host, RoutePress::OpenList);
    session.frame(&mut host);
    assert_eq!(wiring.borrow().built, 2);
    let script = wiring.borrow().script.clone().expect("built again");
    assert_eq!(script.borrow().halts, 0, "nor is a new venue");
    assert_eq!(script.borrow().halt_kept, Some(vec![first]));
    assert!(session.read(&host).kill.broker.expect("built").halted);
}

/// The chart closed with the venue, and the switch is pressed again before
/// another is built: the press waits for it.
#[test]
fn a_press_no_venue_took_reaches_the_next_one() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().halted_on = vec![HaltedAccount {
        login: 7,
        server: "Broker-1".into(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    }];
    for _ in 0..2 {
        session
            .kill(&mut host, true, Actor::Trader)
            .expect("tripped");
        host.tabs.accounts.remove(&1);
        host.tabs.active = 2;
    }
    session.frame(&mut host);
    session.press(&mut host, RoutePress::OpenList);
    session.frame(&mut host);
    assert_eq!(wiring.borrow().built, 2);
    let script = wiring.borrow().script.clone().expect("built again");
    assert_eq!(script.borrow().halts, 1, "pressed there, once");
    assert_eq!(script.borrow().halt_kept.as_ref().map(Vec::len), Some(1));
}

/// A clear is on its way and a second one is refused: the first still counts.
#[test]
fn a_second_clear_refused_does_not_trip_it_again() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    session
        .kill(&mut host, false, Actor::Trader)
        .expect("cleared");
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().refuses_resume = true;
    let refused = session.kill(&mut host, false, Actor::Trader);
    assert_eq!(refused, Err(Refusal::LinkDown));
    session.frame(&mut host);
    let kill = session.read(&host).kill;
    assert!(!kill.tripped && !kill.simulators_halted);
}

/// On screen and in `trade.account.read` alike, for as long as it stands.
#[test]
fn a_halt_that_is_for_another_account_stays_on_screen_and_in_the_read() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session.press(&mut host, RoutePress::OpenList);
    let script = wiring.borrow().script.clone().expect("built");
    let words = "The kill switch is on for 7 at Broker-1".to_owned();
    script.borrow_mut().halt_note = Some(words.clone());
    for _ in 0..3 {
        session.frame(&mut host);
        let sheet = session.sheet().expect("offered").clone();
        assert_eq!(sheet.reconcile, Some((words.clone(), None)));
        let kill = session.read(&host).kill;
        assert_eq!(
            kill.broker.and_then(|broker| broker.note),
            Some(words.clone())
        );
    }
    script.borrow_mut().halt_note = None;
    session.frame(&mut host);
    assert_eq!(session.sheet().expect("offered").reconcile, None);
}

/// Said from the first frame after a restart, without a broker and on a chart
/// opened since, until the trader clears it.
#[test]
fn the_kill_notice_stands_from_a_halt_file_until_the_clear() {
    for offered in [false, true] {
        let (session, _wiring) = session(Some(TradeMode::Demo), None);
        let (mut session, _dir, _file) = restarted(session);
        let source = if offered {
            LIVE
        } else {
            SourceFacts::default()
        };
        let mut host = Host::new(source);
        let said = |session: &BrokerSession, host: &Host| {
            let charts: Vec<_> = host.tabs.accounts.values().collect();
            session.kill_notice(charts[1], &charts)
        };
        for _ in 0..3 {
            session.frame(&mut host);
            let notice = said(&session, &host).expect("on");
            let expected = if offered {
                KillState::NotKnown
            } else {
                KillState::Flat
            };
            assert_eq!(notice.state, expected, "a broker not reached is not flat");
        }
        session
            .kill(&mut host, false, Actor::Trader)
            .expect("cleared");
        session.frame(&mut host);
        assert_eq!(said(&session, &host), None);
    }
}

/// Its bridge must go on closing after a restart, so it is asked for until it
/// is there, but not every frame, and only while the switch is on.
#[test]
fn the_kill_switch_connects_by_itself_and_only_while_it_is_on() {
    let (session, wiring) = session(Some(TradeMode::Demo), Some(LinkState::NeverConnected));
    let (mut session, _dir, _file) = restarted(session);
    let mut host = Host::new(SourceFacts::default());
    session.frame(&mut host);
    assert_eq!(wiring.borrow().built, 0, "broker routes are off");
    host.source = LIVE;
    for (now_ms, revived) in [(0, 0), (29_999, 0), (30_000, 1), (59_999, 1), (60_000, 2)] {
        host.now_ms = now_ms;
        session.frame(&mut host);
        let wiring = wiring.borrow();
        assert_eq!((wiring.built, wiring.revived), (1, revived), "{now_ms}");
    }

    let script = wiring.borrow().script.clone().expect("built");
    for (now_ms, link, revived) in [
        (60_001, LinkState::Up, 2),
        (60_002, LinkState::NeverConnected, 3),
    ] {
        host.now_ms = now_ms;
        script.borrow_mut().link = Some(link);
        session.frame(&mut host);
        assert_eq!(wiring.borrow().revived, revived, "lost, at once: {now_ms}");
    }

    let (mut session, wiring) = self::session(Some(TradeMode::Demo), None);
    session.frame(&mut host);
    assert_eq!(wiring.borrow().built, 0, "off, nothing is built");
}

/// The bridge may refuse, or say nothing: nothing is let go before it said yes.
#[test]
fn a_clear_lets_go_only_once_the_bridge_confirmed() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().kill.held_here = true;
    let clear = |session: &mut BrokerSession, host: &mut Host| {
        script.borrow_mut().clears = Some(false);
        session
            .kill(host, false, Actor::Trader)
            .expect("the bridge is asked");
    };
    let still_on = |session: &BrokerSession, host: &Host, words: &str| {
        let kill = session.read(host).kill;
        assert!(kill.tripped && kill.simulators_halted, "{words}");
        assert_eq!(kill.clear.as_deref(), Some(words));
        let view = &host.tabs.accounts[&1];
        let notice = session.kill_notice(view, &[view]).expect("on");
        assert_eq!(notice.row.expect("on").subs, [words]);
    };
    clear(&mut session, &mut host);
    for (now_ms, words) in [
        (0, "Clearing…"),
        (4_999, "Clearing…"),
        (5_000, "Still on: no answer from the bridge."),
    ] {
        host.now_ms = now_ms;
        session.frame(&mut host);
        still_on(&session, &host, words);
    }
    clear(&mut session, &mut host);
    script.borrow_mut().kill.kept = Some("1 position is open".to_owned());
    session.frame(&mut host);
    let refused = "Still on: at the last try the bridge could not clear it: 1 position is open.";
    still_on(&session, &host, refused);

    script.borrow_mut().kill.kept = None;
    clear(&mut session, &mut host);
    script.borrow_mut().clears = Some(true);
    session.frame(&mut host);
    let kill = session.read(&host).kill;
    assert!(!kill.tripped && !kill.simulators_halted && kill.clear.is_none());
}

/// Pressed again, the switch forgets the clear on its way.
#[test]
fn a_press_after_a_clear_stands() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let press = |session: &mut BrokerSession, host: &mut Host, on| {
        session.kill(host, on, Actor::Trader).expect("taken");
    };
    press(&mut session, &mut host, true);
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().clears = Some(false);
    press(&mut session, &mut host, false);
    press(&mut session, &mut host, true);
    script.borrow_mut().clears = Some(true);
    session.frame(&mut host);
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.simulators_halted && kill.clear.is_none());
}

/// With a broker configured that cannot be asked, it stays on; with none, the
/// clear waits for nobody and takes the file along, or the next start would be
/// blocked again.
#[test]
fn a_clear_without_a_bridge_stays_on_or_takes_the_halt_file_along() {
    let (session, _wiring) = session_without_terminal();
    let (mut session, dir, file) = restarted(session);
    let mut host = Host::new(LIVE);
    session.frame(&mut host);
    let refused = session.kill(&mut host, false, Actor::Trader);
    assert_eq!(refused, Err(Refusal::LinkDown));
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.simulators_halted && file.exists());

    host.source = SourceFacts::default();
    session
        .kill(&mut host, false, Actor::Trader)
        .expect("nobody to wait for");
    let kill = session.read(&host).kill;
    assert!(!kill.tripped && !kill.simulators_halted && !file.exists());

    // Not to be removed as a file: as one that another program holds.
    let (session, _wiring) = session_without_terminal();
    let mut session = session.halt_file(Some(dir.path().to_path_buf()));
    let refused = session.kill(&mut host, false, Actor::Trader);
    assert_eq!(refused, Err(Refusal::HaltFileKept));
    let kill = session.read(&host).kill;
    assert!(kill.tripped && kill.simulators_halted);
}

/// The press is the emergency path: each chart's simulator, then the broker in
/// it, chart after chart, all before the call returns. A clear asks the broker
/// alone, once, and the simulators follow its answer.
#[test]
fn a_press_halts_every_venue_at_once_and_a_clear_asks_the_broker_first() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    let dir = ScratchDir::new("press-order");
    for (key, name) in [(1, "simulator 1"), (2, "simulator 2")] {
        let (venue, script) = broker(TradeMode::Demo);
        script.borrow_mut().heard = (name, Rc::clone(&heard));
        let mut account = PaperAccount::with_venue(dir.path().join(name), venue);
        account.set_symbol("WINZ26");
        host.tabs.accounts.insert(key, account);
    }
    let demo = RouteRequest::new(Route::Demo, Actor::Trader, None);
    session.request(&mut host, demo).expect("DEMO arms");
    let script = wiring.borrow().script.clone().expect("built");
    script.borrow_mut().heard = ("broker", Rc::clone(&heard));
    session.frame(&mut host);
    assert!(heard.borrow().is_empty());

    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    let press = ["halt simulator 1", "halt broker", "halt simulator 2"];
    assert_eq!(heard.take(), press);
    session.frame(&mut host);
    assert!(heard.take().is_empty(), "pressed once");

    script.borrow_mut().clears = Some(false);
    session
        .kill(&mut host, false, Actor::Trader)
        .expect("asked");
    session.frame(&mut host);
    assert_eq!(heard.take(), ["resume broker"]);
    script.borrow_mut().clears = Some(true);
    session.frame(&mut host);
    assert_eq!(heard.take(), ["resume simulator 1", "resume simulator 2"]);
}

#[test]
fn the_traders_press_asks_for_the_link_also_while_it_reads_up_and_says_why_not() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session.press(&mut host, RoutePress::OpenList);
    session.press(&mut host, RoutePress::OpenList);
    let asked = |wiring: &Wiring| (wiring.revived, wiring.by_hand);
    assert_eq!(asked(&wiring.borrow()), (0, 1), "a healthy link");

    let why = "the plugin lost a line and takes no entries";
    wiring.borrow_mut().trouble = Some(why.to_owned());
    session.press(&mut host, RoutePress::OpenList);
    assert_eq!(asked(&wiring.borrow()), (1, 2));
    session.frame(&mut host);
    assert_eq!(asked(&wiring.borrow()), (1, 2), "only at a press");
    let sheet = session.sheet().expect("offered");
    assert_eq!(sheet.reconcile, Some((why.to_owned(), None)));
    assert_eq!(sheet.rows[1].subs.last().map(String::as_str), Some(why));
}

#[test]
fn the_press_for_the_stop_reaches_the_venue_and_an_agent_is_held_to_the_route() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    assert_eq!(
        session.protect_again(&mut host, Actor::Trader),
        Err(Refusal::NoAccount)
    );
    session
        .request(
            &mut host,
            RouteRequest::new(Route::Demo, Actor::Trader, None),
        )
        .expect("DEMO arms for the trader");
    let script = wiring.borrow().script.clone().expect("built");
    assert_eq!(session.protect_again(&mut host, Actor::Trader), Ok(None));
    assert_eq!(script.borrow().protects, 1);
    assert_eq!(
        session.protect_again(&mut host, Actor::Agent),
        Err(Refusal::AgentOrdersOff)
    );
    assert_eq!(script.borrow().protects, 1);
}

#[test]
fn the_exit_ends_the_connector_and_keeps_the_venue_heard_until_it_has_ended() {
    let (mut session, wiring) = session(Some(TradeMode::Demo), None);
    let mut host = Host::new(LIVE);
    session.press(&mut host, RoutePress::OpenList);
    let script = wiring.borrow().script.clone().expect("built");
    for (turn, ended) in [(1, false), (2, true)] {
        wiring.borrow_mut().running = !ended;
        host.now_ms = turn * 1_000;
        assert_eq!(session.wind_down(&mut host), ended, "turn {turn}");
        assert_eq!(wiring.borrow().ending, turn as usize);
        assert_eq!(script.borrow().ticked.last(), Some(&host.now_ms));
    }
}
