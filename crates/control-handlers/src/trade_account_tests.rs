use crate::trade::PLACE_CAPABILITY_ID;
use quantick_control::error::codes;
use quantick_paper::route::{AccountRoute, RouteFacts};
use serde_json::json;

use super::*;
use crate::test_support::run_call;
use crate::test_support::{FakeAccess, FakeWindow, NoDesk};
use crate::trade::{CAPABILITY_VERSION, PaperOwner, TradeDesk};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_session::paper::SharedChange;

/// A window whose route the calls drive, with a terminal logged into a demo
/// account and no chart: every rule is the route's, so no desk is needed.
struct RouteWindow {
    route: AccountRoute,
    facts: RouteFacts,
    allow_agent_orders: bool,
}

impl RouteWindow {
    fn demo() -> Self {
        Self {
            route: AccountRoute::new(),
            facts: RouteFacts {
                broker_enabled: true,
                source_routes: true,
                account: Some(Route::Demo),
                account_key: None,
                link_up: true,
                exposure: false,
            },
            allow_agent_orders: false,
        }
    }
}

impl crate::lend::WorkspaceLender for RouteWindow {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for RouteWindow {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _change: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
    fn account_route(&mut self) -> Option<AccountRouteResult> {
        Some(AccountRouteResult {
            route: self.route.route().id().to_owned(),
            orders_to: String::new(),
            title: String::new(),
            broker_enabled: self.facts.broker_enabled,
            locked: false,
            accounts: Vec::new(),
            footer: None,
            leave_pending: self.route.leaving(),
            kill: quantick_paper::route::KillReport::default(),
            reconcile: Default::default(),
        })
    }
    fn request_route(&mut self, request: RouteRequest) -> Result<(), Refusal> {
        let RouteRequest {
            route,
            actor,
            leave,
        } = request;
        self.route
            .request(route, actor, &self.facts, leave)
            .map(|_| ())
    }
    fn broker_write_block(&mut self, actor: Actor) -> Option<Refusal> {
        self.route.write_block(actor, self.allow_agent_orders)
    }
}

fn route_code(error: &ControlError) -> Option<&str> {
    error.context.details.as_ref()?["route_code"].as_str()
}

#[test]
fn the_account_calls_register_read_and_write() {
    let mut registry =
        quantick_control_host::actions::ActionRegistry::<RouteWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).expect("the family docks");
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("read is registered");
    assert!(read.descriptor.read_only);
    for id in [SELECT_CAPABILITY_ID, DISARM_CAPABILITY_ID] {
        let action = registry
            .lookup(id, CAPABILITY_VERSION)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert!(!action.descriptor.read_only, "{id} changes the route");
    }
    let disarm = registry.lookup(DISARM_CAPABILITY_ID, 1).unwrap();
    assert!(disarm.descriptor.risk_reducing);
}

#[test]
fn an_agent_is_refused_arming_with_a_code_and_the_refusal_is_journaled() {
    let mut window = RouteWindow::demo();
    let mut access = FakeAccess::with_budget(0);
    let refused = run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::assistant(),
        &json!({ "route": "demo" }),
    )
    .expect_err("an agent never arms");
    assert_eq!(refused.code.as_str(), codes::PERMISSION_DENIED);
    assert_eq!(route_code(&refused), Some("route.agent_cannot_arm"));
    assert_eq!(window.route.route(), Route::Sim);
    assert_eq!(access.events.len(), 1, "the refused ask is on the record");
}

#[test]
fn real_is_refused_to_every_named_call_and_demo_reaches_the_trader() {
    let mut window = RouteWindow::demo();
    let mut access = FakeAccess::with_budget(0);
    let refused = run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::trader(),
        &json!({ "route": "real" }),
    )
    .expect_err("REAL needs the hold");
    assert_eq!(route_code(&refused), Some("route.real_needs_hold"));
    let armed = run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::trader(),
        &json!({ "route": "demo" }),
    )
    .expect("the trader arms DEMO by name");
    assert_eq!(armed["route"], "demo");
}

#[test]
fn an_agent_may_disarm_and_its_broker_orders_are_refused_before_the_desk() {
    let mut window = RouteWindow::demo();
    let mut access = FakeAccess::with_budget(0);
    let trader = FakeWindow::trader();
    run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &trader,
        &json!({ "route": "demo" }),
    )
    .expect("armed");

    let mut registry =
        quantick_control_host::actions::ActionRegistry::<RouteWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).expect("the family docks");
    let place = registry.lookup(PLACE_CAPABILITY_ID, 1).unwrap();
    let refused = (place.handler)(
        &mut window,
        &mut access,
        &FakeWindow::assistant(),
        &json!({ "side": "buy", "kind": "market", "quantity": "1" }),
    )
    .expect_err("allow_agent_orders is off");
    assert_eq!(route_code(&refused), Some("route.agent_orders_off"));

    let disarmed = run_call::<AccountDisarmInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::assistant(),
        &json!({}),
    )
    .expect("an agent may go back to the simulator");
    assert_eq!(disarmed["route"], "sim");
}

#[test]
fn an_unknown_route_is_an_invalid_request() {
    let mut window = RouteWindow::demo();
    let mut access = FakeAccess::with_budget(0);
    let refused = run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::trader(),
        &json!({ "route": "live" }),
    )
    .expect_err("no such route");
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
}

/// A host with no tabs and broker routes off: the session's own answers.
struct NoTabs;

impl quantick_paper::route::AccountsPort for NoTabs {
    fn active_tab(&self) -> u64 {
        0
    }
    fn account(&self, _key: u64) -> Option<&quantick_paper::PaperAccount> {
        None
    }
    fn account_mut(&mut self, _key: u64) -> Option<&mut quantick_paper::PaperAccount> {
        None
    }
    fn tabs(&self) -> Vec<u64> {
        Vec::new()
    }
}

impl quantick_paper::route::RouteHost for NoTabs {
    fn source(&self) -> quantick_paper::route::SourceFacts {
        quantick_paper::route::SourceFacts::default()
    }
    fn now_ms(&self) -> i64 {
        0
    }
    fn ticket_quantity(&self) -> Option<rust_decimal::Decimal> {
        None
    }
    fn toast(&mut self, _text: String) {}
}

/// A window that answers only `route_call`: the three calls go through it.
struct SessionWindow(quantick_paper::route::BrokerSession);

impl crate::lend::WorkspaceLender for SessionWindow {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for SessionWindow {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _change: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
    fn route_call(&mut self) -> Option<quantick_paper::route::RouteCall<'_>> {
        Some(quantick_paper::route::RouteCall::new(
            &mut self.0,
            Box::new(NoTabs),
        ))
    }
}

#[test]
fn the_calls_reach_the_route_session_through_its_call() {
    let mut window = SessionWindow(quantick_paper::route::BrokerSession::default());
    let mut access = FakeAccess::with_budget(0);
    let trader = FakeWindow::trader();
    let now = run_call::<AccountReadInput, _>(&mut window, &mut access, &trader, &json!({}))
        .expect("the read answers");
    assert_eq!(now["route"], "sim");
    assert_eq!(now["broker_enabled"], false);
    let refused = run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &trader,
        &json!({ "route": "demo" }),
    )
    .expect_err("broker routes are off");
    assert_eq!(route_code(&refused), Some("route.broker_off"));
    assert!(
        window
            .route_call()
            .is_some_and(|call| call.write_block(Actor::Agent).is_none())
    );
}

/// An agent's order waits out a reconnect; the trader's hand is not asked,
/// as a click never was.
#[test]
fn a_reconnecting_route_refuses_every_broker_order_but_the_hand_s() {
    let mut window = RouteWindow::demo();
    window.allow_agent_orders = true;
    let mut access = FakeAccess::with_budget(0);
    run_call::<AccountSelectInput, _>(
        &mut window,
        &mut access,
        &FakeWindow::trader(),
        &json!({ "route": "demo" }),
    )
    .expect("armed");
    window.facts.link_up = false;
    window.route.observe(&window.facts, 1_000);

    let mut registry =
        quantick_control_host::actions::ActionRegistry::<RouteWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).expect("the family docks");
    let place = registry.lookup(PLACE_CAPABILITY_ID, 1).unwrap();
    let order = json!({ "side": "buy", "kind": "market", "quantity": "1" });
    let mut place_as = |actor| (place.handler)(&mut window, &mut access, &actor, &order);
    let refused = place_as(FakeWindow::assistant())
        .expect_err("nothing an agent sends reaches the broker while it reconnects");
    assert_eq!(route_code(&refused), Some("route.reconnecting"));
    assert_eq!(refused.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(
        !refused.retryable,
        "a retry past the grace would fill on the simulator"
    );
    let hand = place_as(FakeWindow::trader());
    assert_ne!(
        hand.as_ref().err().and_then(route_code),
        Some("route.reconnecting"),
        "the hand reaches the desk: {hand:?}"
    );
}

#[test]
fn an_agent_trips_the_kill_switch_but_only_the_trader_clears_it() {
    use crate::trade_kill::Kill;
    let mut window = SessionWindow(quantick_paper::route::BrokerSession::default());
    let mut access = FakeAccess::with_budget(0);
    let (agent, trader) = (FakeWindow::assistant(), FakeWindow::trader());
    let tripped = run_call::<Kill<true>, _>(&mut window, &mut access, &agent, &json!({}))
        .expect("an agent may trip it");
    assert_eq!(tripped["tripped"], true);
    let refused = run_call::<Kill<false>, _>(&mut window, &mut access, &agent, &json!({}))
        .expect_err("an agent never clears it");
    assert_eq!(route_code(&refused), Some("route.agent_cannot_clear_kill"));
    assert_eq!(refused.code.as_str(), codes::PERMISSION_DENIED);
    let read =
        run_call::<AccountReadInput, _>(&mut window, &mut access, &agent, &json!({})).unwrap();
    assert_eq!(read["kill"]["tripped"], true, "still tripped");
    let cleared = run_call::<Kill<false>, _>(&mut window, &mut access, &trader, &json!({}))
        .expect("the trader clears it");
    assert_eq!(cleared["tripped"], false);
    assert_eq!(cleared["broker"], serde_json::Value::Null);
}

#[test]
fn only_the_trader_acknowledges_a_broker_mismatch_and_the_read_reports_it() {
    use crate::trade_reconcile::Ack;
    let mut window = SessionWindow(quantick_paper::route::BrokerSession::default());
    let mut access = FakeAccess::with_budget(0);
    let agent = FakeWindow::assistant();
    let refused = run_call::<Ack, _>(&mut window, &mut access, &agent, &json!({"revision": 0}))
        .expect_err("an agent never acknowledges");
    assert_eq!(
        route_code(&refused),
        Some("route.agent_cannot_ack_reconcile")
    );
    assert_eq!(refused.code.as_str(), codes::PERMISSION_DENIED);
    let read =
        run_call::<AccountReadInput, _>(&mut window, &mut access, &agent, &json!({})).unwrap();
    let reconcile = &read["reconcile"];
    assert_eq!(reconcile["mismatches"], json!([]));
    assert_eq!(reconcile["account_unread"], false);
}

/// One chart, `WINZ26` marked at 100, whose route offers a demo broker.
struct OneTab(quantick_paper::PaperAccount);

impl quantick_paper::route::AccountsPort for OneTab {
    fn active_tab(&self) -> u64 {
        1
    }
    fn account(&self, key: u64) -> Option<&quantick_paper::PaperAccount> {
        (key == 1).then_some(&self.0)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut quantick_paper::PaperAccount> {
        (key == 1).then_some(&mut self.0)
    }
    fn tabs(&self) -> Vec<u64> {
        vec![1]
    }
}

impl quantick_paper::route::RouteHost for &mut OneTab {
    fn source(&self) -> quantick_paper::route::SourceFacts {
        quantick_paper::route::SourceFacts {
            broker_enabled: true,
            source_routes: true,
            replay: false,
        }
    }
    fn now_ms(&self) -> i64 {
        0
    }
    fn ticket_quantity(&self) -> Option<rust_decimal::Decimal> {
        None
    }
    fn toast(&mut self, _text: String) {}
}

impl quantick_paper::route::AccountsPort for &mut OneTab {
    fn active_tab(&self) -> u64 {
        1
    }
    fn account(&self, key: u64) -> Option<&quantick_paper::PaperAccount> {
        (**self).account(key)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut quantick_paper::PaperAccount> {
        (**self).account_mut(key)
    }
    fn tabs(&self) -> Vec<u64> {
        vec![1]
    }
}

type Script = std::rc::Rc<std::cell::RefCell<quantick_paper::fake_broker::Script>>;

/// Builds the demo broker double once and keeps its script.
struct Demo(std::rc::Rc<std::cell::RefCell<Option<Script>>>);

impl quantick_trading::BrokerConnector for Demo {
    fn connect(&mut self, _symbol: &str) -> Option<Box<dyn quantick_trading::BrokerVenue>> {
        let (venue, script) =
            quantick_paper::fake_broker::broker(quantick_trading::TradeMode::Demo);
        *self.0.borrow_mut() = Some(script);
        Some(venue)
    }
}

/// A window whose route holds the demo broker on its one chart.
struct LiveWindow(quantick_paper::route::BrokerSession, OneTab);

impl crate::lend::WorkspaceLender for LiveWindow {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for LiveWindow {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _change: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
    fn route_call(&mut self) -> Option<quantick_paper::route::RouteCall<'_>> {
        Some(quantick_paper::route::RouteCall::new(
            &mut self.0,
            Box::new(&mut self.1),
        ))
    }
}

/// Over a close with no answer the named flatten answers why nothing went, and
/// the call after that answer sends another close.
#[test]
fn a_flatten_over_an_unclear_close_answers_before_it_sends() {
    use quantick_trading::{OrderIntent, TradeMode, broker::UNCLEAR_CLOSE};
    let dir = crate::scratch::ScratchDir::new("handler-unclear-close");
    let mut account = quantick_paper::PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    let (venue, script) = quantick_paper::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    let print = |agg_id| quantick_engine::Trade {
        agg_id,
        timestamp_ms: 1_000,
        price: rust_decimal::Decimal::from(100),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    account.on_trade(&print(1));
    let long = OrderIntent::market(quantick_engine::Side::Buy, rust_decimal::Decimal::ONE);
    account.venue_mut().submit(long);
    account.on_trade(&print(2));
    account.poll_broker(1_000);
    script.borrow_mut().unclear = vec!["s1-2".to_owned()];
    let mut window = crate::test_support::DeskWindow::new(account);
    let mut access = FakeAccess::with_budget(0);
    let agent = FakeWindow::assistant();
    // Reverse asks in its own words, and is no flatten's first call.
    let reversed =
        run_call::<crate::trade::ReversePosition, _>(&mut window, &mut access, &agent, &json!({}))
            .expect("an answer, not an error");
    assert_eq!(reversed["accepted"], false, "{reversed}");
    let why = reversed["rejected_because"].as_str().expect("a reason");
    assert!(why.ends_with("reverse again to send it anyway"), "{why}");
    window.desk.tell_broker_time(1_008);
    let mut call = |window: &mut crate::test_support::DeskWindow| {
        run_call::<crate::trade::FlattenPosition, _>(window, &mut access, &agent, &json!({}))
            .expect("an answer, not an error")
    };
    let first = call(&mut window);
    assert_eq!(first["accepted"], false, "{first}");
    let why = first["rejected_because"].as_str().expect("a reason");
    assert!(why.contains(UNCLEAR_CLOSE), "{why}");
    window.desk.tell_broker_time(1_016);
    let second = call(&mut window);
    assert_eq!(second["accepted"], true, "{second}");
    assert_eq!(script.borrow().by_hand, [false, false, true]);
    // Part of it closed: accepted, and the answer says what still waits.
    script.borrow_mut().free_part = Some((1.into(), 1.into()));
    let part = call(&mut window);
    assert_eq!(part["accepted"], true, "{part}");
    let note = part["note"].as_str().expect("a note");
    assert!(note.starts_with("closing 1; 1 more is waiting"), "{note}");
}

#[test]
fn the_traders_ack_through_the_call_names_the_revision_it_read() {
    use crate::trade_reconcile::Ack;
    use quantick_trading::reconcile::{Mismatch, MismatchKind};
    let dir = crate::scratch::ScratchDir::new("handler-reconcile-ack");
    let mut account = quantick_paper::PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    let built = std::rc::Rc::new(std::cell::RefCell::new(None));
    let session = quantick_paper::route::BrokerSession::new(Box::new(Demo(built.clone())), false);
    let mut window = LiveWindow(session, OneTab(account));
    let demo = RouteRequest::new(quantick_paper::route::Route::Demo, Actor::Trader, None);
    window.request_route(demo).expect("DEMO arms");
    let print = quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: rust_decimal::Decimal::from(100),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    window.1.0.on_trade(&print);
    let script = built.borrow().clone().expect("built");
    script.borrow_mut().reconcile.mismatches = vec![Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket: Some(9),
        kind: MismatchKind::PositionUnbooked {
            broker: rust_decimal::Decimal::from(2),
        },
    }];
    script.borrow_mut().reconcile.revision = 4;
    let mut access = FakeAccess::with_budget(0);
    let trader = FakeWindow::trader();
    let stale = run_call::<Ack, _>(&mut window, &mut access, &trader, &json!({"revision": 3}))
        .expect_err("a stale revision");
    assert_eq!(route_code(&stale), Some("route.reconcile_refused"));
    let acked = run_call::<Ack, _>(&mut window, &mut access, &trader, &json!({"revision": 4}))
        .expect("the trader acks what was read");
    assert_eq!(acked["revision"], 4);
    assert_eq!(acked["acked"][0]["ticket"], 9);
}

#[test]
fn the_press_for_the_stop_is_a_registered_call_that_answers_what_the_venue_said() {
    use crate::trade_position::{PROTECT_AGAIN_CAPABILITY_ID, PROTECT_AGAIN_EVENT_KIND};
    let dir = crate::scratch::ScratchDir::new("handler-protect-again");
    let mut account = quantick_paper::PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    let built = std::rc::Rc::new(std::cell::RefCell::new(None));
    let session = quantick_paper::route::BrokerSession::new(Box::new(Demo(built.clone())), false);
    let mut window = LiveWindow(session, OneTab(account));
    let demo = RouteRequest::new(quantick_paper::route::Route::Demo, Actor::Trader, None);
    window.request_route(demo).expect("DEMO arms");
    let script = built.borrow().clone().expect("built");

    let mut registry =
        quantick_control_host::actions::ActionRegistry::<LiveWindow, FakeAccess>::new();
    crate::trade_position::register(&mut registry).expect("the family docks");
    let again = registry.lookup(PROTECT_AGAIN_CAPABILITY_ID, 1).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let mut press = |actor, input| (again.handler)(&mut window, &mut access, &actor, &input);

    let refused = press(FakeWindow::assistant(), json!({})).expect_err("agent orders are off");
    assert_eq!(route_code(&refused), Some("route.agent_orders_off"));
    press(FakeWindow::trader(), json!({ "stop": "99" })).expect_err("it takes no level");
    assert_eq!(script.borrow().protects, 0, "nothing reached the venue");

    let wrong = "the stop is not at the broker";
    script.borrow_mut().stop_trouble = Some(wrong.to_owned());
    let sent = press(FakeWindow::trader(), json!({})).expect("asked");
    assert_eq!(sent, json!({ "refused": null, "stop_trouble": wrong }));
    script.borrow_mut().refuses_stop = Some("no level is known");
    let told = press(FakeWindow::trader(), json!({})).expect("an answer, not an error");
    assert_eq!(told["refused"], "no level is known", "{told}");
    assert_eq!(script.borrow().protects, 2);
    let journaled = access.events.iter();
    let journaled = journaled.filter(|event| event.kind.as_str() == PROTECT_AGAIN_EVENT_KIND);
    assert_eq!(
        journaled.count(),
        2,
        "one row for each press that was answered"
    );
}
