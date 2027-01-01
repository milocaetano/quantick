//! The connector against real child processes: this test program, started again as
//! the reference plugin or as a small scripted one. The clock is the test's.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use quantick_broker_plugin::machine::{HALT_CUT_OFF, MODE_REFUSED, SESSION_ENDING};
use quantick_engine::Side;
use quantick_plugin_conformance::{Broker as _, BrokerRequest, FakeBroker, Hold, reference};
use quantick_sources::config::MapRefusal;
use quantick_sources::plugin::{AccountName, TradeMode};
use quantick_trading::broker::LinkState;
use quantick_trading::{Bracket, CloseAmount, OrderIntent, RejectReason, VenueEvent, VenueNotice};
use quantick_workspace::write_refusal::refuse_test_writes;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::runner::{Ending, NUMBER_NOT_STORED};
use super::*;
use crate::scratch::ScratchDir;

/// Longer than any end the session allows a plugin.
const PATIENCE: Duration = Duration::from_secs(20);
const CHART: &str = "WINFUT";
const NOW: i64 = 1_800_000_000_000;
/// In the plugin's folder: one line for each start.
const STARTS: &str = "starts.txt";
/// In the plugin's folder: the last snapshot request a scripted plugin got.
const ASKED: &str = "asked.txt";
/// In the plugin's folder: the process ends at once while it is there.
const DIE: &str = "die";

/// Not a test: the plugin process. It passes at once in a normal run.
#[test]
fn plugin_process() {
    let args: Vec<String> = (std::env::args().skip_while(|arg| arg != "--").skip(1)).collect();
    let Some((mode, args)) = args.split_first() else {
        return;
    };
    let after = |name: &str| {
        let at = args.iter().position(|arg| arg == name)?;
        args.get(at + 1).cloned()
    };
    let Some(secret_file) = after("--secret-file") else {
        return;
    };
    let mut starts = std::fs::File::options()
        .create(true)
        .append(true)
        .open(STARTS)
        .unwrap();
    writeln!(starts, "started").unwrap();
    std::thread::spawn(|| {
        loop {
            if Path::new(DIE).exists() {
                die();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    if mode == "reference" {
        reference::main(args.iter().cloned());
        return;
    }

    let port: u16 = after("--port").unwrap().parse().unwrap();
    let mut core = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let lines = BufReader::new(core.try_clone().unwrap()).lines();
    let mut say = |line: Value| core.write_all(format!("{line}\n").as_bytes()).unwrap();
    say(json!({
        "type": "hello", "protocol": 1, "plugin_id": REFERENCE_PLUGIN, "version": "0.1.0",
        "secret": std::fs::read_to_string(secret_file).unwrap(),
        "execution": {
            "version": 1, "venue": "Test", "stops": "limit", "linked_exits": true,
            "flatten_cancels": "own"
        }
    }));
    match mode.as_str() {
        "loses_a_line" => say(json!({"type": "exec_account", "login": "no number"})),
        "names_no_account" => say(json!({
            "type": "exec_account", "login": 1, "server": " ", "company": "Test",
            "trade_mode": "demo", "margin_mode": "netting", "currency": "BRL"
        })),
        "says_it_again" => {
            say(json!({"type": "exec_status", "entries": "no word of the protocol"}));
            // Late enough for a poll between the two.
            std::thread::sleep(Duration::from_millis(200));
            say(json!({"type": "exec_status", "entries": "allowed"}));
            std::fs::write(ASKED, "0").unwrap();
        }
        "linked" => say(json!({"type": "exec_link", "up": true})),
        _ => {}
    }
    for line in lines.map_while(Result::ok) {
        let message: Value = serde_json::from_str(&line).unwrap();
        match message["type"].as_str().unwrap() {
            "shutdown" => return,
            // Its hello was read by now.
            _ if mode == "dies" => die(),
            "exec_snapshot_request" => {
                std::fs::write(ASKED, message["request"].to_string()).unwrap();
            }
            "flatten" if mode == "answers" => say(json!({
                "type": "flatten_result", "request": message["request"], "sent": true,
                "orders": []
            })),
            _ => {}
        }
    }
}

#[expect(clippy::exit, reason = "a crash of the plugin, from beside its loop")]
fn die() -> ! {
    std::process::exit(101)
}

/// A plugin installed in a temporary home, its broker, and the connector over it.
struct Bench {
    clock: Arc<AtomicI64>,
    connector: PluginVenueConnector,
    venue: Option<Box<dyn BrokerVenue>>,
    /// Outlives the plugin, as a real one does.
    broker: FakeBroker,
    dir: ScratchDir,
}

impl Bench {
    /// With the plugin in `mode`, the grant changed by `grant`, and not started.
    fn new(mode: &str, grant: Value) -> Self {
        let dir = ScratchDir::new("plugin-venue");
        let broker = FakeBroker::start().unwrap();
        let mut settings = json!({
            "enabled": true, "treat_as_real": false, "price_check": false,
            "config": dir.write("plugin.json", &json!({"broker": broker.port()}).to_string()),
            "symbols": {CHART: {"symbol": "WINZ26", "tick": "5"}}
        });
        for (key, value) in grant.as_object().unwrap() {
            settings[key] = value.clone();
        }
        let clock = Arc::new(AtomicI64::new(NOW));
        let connector = connector(&dir, mode, settings, &clock);
        Self {
            clock,
            connector,
            venue: None,
            broker,
            dir,
        }
    }

    /// Started, and ready to take an entry.
    fn trading(grant: Value) -> Self {
        let mut bench = Self::new("reference", grant);
        assert!(bench.connect(), "{:?}", bench.connector.trouble());
        bench.until("an open gate", |bench| {
            bench.venue().entry_block().is_none()
        });
        bench
    }

    fn connect(&mut self) -> bool {
        self.venue = self.connector.connect(CHART);
        self.venue.is_some()
    }

    fn venue(&mut self) -> &mut dyn BrokerVenue {
        self.venue.as_deref_mut().unwrap()
    }

    fn runner(&self) -> MutexGuard<'_, Runner> {
        self.connector.runner().unwrap()
    }

    fn runs(&self) -> bool {
        self.runner().live.is_some()
    }

    fn ending(&self) -> Option<Ending> {
        self.runner().live.as_ref()?.ending
    }

    /// End the session as after a lost line.
    fn renew(&self) {
        let mut runner = self.runner();
        runner.live.as_mut().unwrap().ending = Some(Ending::Renewal);
    }

    fn pass(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::Relaxed);
    }

    /// One frame of the window, `ms` after the last.
    fn frame(&mut self, ms: i64) -> Vec<VenueEvent> {
        self.pass(ms);
        let now_ms = self.clock.load(Ordering::Relaxed);
        let venue = self.venue();
        venue.clock(now_ms);
        let mut events = venue.poll();
        events.extend(venue.tick(now_ms));
        events
    }

    fn until(&mut self, what: &str, ready: impl Fn(&mut Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !ready(self) {
            assert!(Instant::now() < deadline, "{what} never came");
            self.frame(5);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn until_connected(&mut self) {
        self.until("the hello", |bench| {
            let runner = bench.runner();
            runner.live.as_ref().is_some_and(|live| live.connected)
        });
    }

    fn starts(&self) -> usize {
        let written = std::fs::read_to_string(self.dir.join(STARTS));
        written.map_or(0, |text| text.lines().count())
    }

    /// The process dies, and the connector hears of it.
    fn kill(&mut self) {
        self.dir.write(DIE, "");
        self.until("the end", |bench| !bench.runs());
        std::fs::remove_file(self.dir.join(DIE)).unwrap();
    }

    fn placed(&mut self) -> usize {
        let requests = self.broker.requests_received();
        let places = |request: &&BrokerRequest| matches!(request, BrokerRequest::Place(_));
        requests.iter().filter(places).count()
    }

    fn doubts(&mut self) -> usize {
        self.venue().reconcile().mismatches.len()
    }
}

impl Drop for Bench {
    /// The broker waits for its plugin to be gone.
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join(DIE), "");
    }
}

fn connector(
    dir: &ScratchDir,
    mode: &str,
    grant: Value,
    clock: &Arc<AtomicI64>,
) -> PluginVenueConnector {
    let grant = serde_json::from_value(grant).unwrap();
    let numbers = dir.join("numbers").join("requests.json");
    let mut connector = PluginVenueConnector::new(REFERENCE_PLUGIN.to_owned(), grant, numbers);
    let manifest: PluginManifest = serde_json::from_value(json!({
        "schema": 1, "id": REFERENCE_PLUGIN, "name": "Reference", "short_name": "REF",
        "chip": "R", "version": "0.1.0", "capabilities": ["execution"],
        // The test harness reads what follows `--` as names of tests.
        "command": [
            std::env::current_exe().unwrap(), "plugin_venue::tests::plugin_process", "--exact",
            "--nocapture", "--", mode
        ]
    }))
    .unwrap();
    let folder = dir.path().to_path_buf();
    connector.find = Box::new(move |_| Some((manifest.clone(), folder.clone())));
    let time = Arc::clone(clock);
    connector.clock = Arc::new(move || time.load(Ordering::Relaxed));
    connector
}

fn buy() -> OrderIntent {
    OrderIntent::market(Side::Buy, Decimal::ONE)
}

#[test]
fn a_market_order_reaches_the_broker_once() {
    let mut bench = Bench::trading(json!({}));
    let events = bench.venue().submit(buy());
    assert!(matches!(events[..], [VenueEvent::Placed(_)]), "{events:?}");
    bench.until("the order", |bench| bench.placed() > 0);
    for _ in 0..50 {
        bench.frame(100);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(bench.placed(), 1);
    assert_eq!(bench.starts(), 1);
}

#[test]
fn the_grants_offset_sets_the_limit_of_the_stop_the_broker_gets() {
    let mut bench = Bench::trading(json!({"stop_limit_offset_ticks": 7}));
    let bracket = Bracket::whole(Some(Decimal::from(1_000)), None);
    bench.broker.say_tick("WINZ26", Decimal::from(5));
    // Refused, with nothing sent, until the price step has arrived.
    bench.until("an entry taken", |bench| {
        let events = bench.venue().submit(buy().with_bracket(bracket));
        matches!(events[..], [VenueEvent::Placed(_)])
    });
    bench.until("the order", |bench| bench.placed() > 0);
    let requests = bench.broker.requests_received();
    let [BrokerRequest::Place(Some(entry)), ..] = &requests[..] else {
        panic!("{requests:?}");
    };
    bench.broker.fill(entry, Decimal::ONE, Decimal::from(1_100));
    bench.until("the stop", |bench| {
        let orders = bench.broker.orders();
        orders.iter().any(|order| order.stop_price.is_some())
    });
    let orders = bench.broker.orders();
    let stop = orders
        .iter()
        .find(|order| order.stop_price.is_some())
        .unwrap();
    assert_eq!(stop.stop_price, Some(Decimal::from(1_000)));
    // Seven ticks of 5 under the stop of a long.
    assert_eq!(stop.price, Some(Decimal::from(965)));
}

#[test]
fn a_plugin_that_dies_in_an_order_is_started_again_and_sends_nothing_twice() {
    let mut bench = Bench::trading(json!({}));
    bench.broker.hold(Hold::Orders, true);
    bench.venue().submit(buy());
    bench.until("the order", |bench| bench.placed() == 1);
    bench.kill();
    assert_eq!(bench.doubts(), 1);

    // No two starts within 2 s.
    bench.runner().started_ms = bench.clock.load(Ordering::Relaxed);
    bench.pass(1_999);
    bench.connector.revive(CHART);
    assert!(!bench.runs());
    bench.pass(1);
    bench.connector.revive(CHART);
    assert!(bench.runs());
    bench.connector.revive(CHART);
    bench.until("the link", |bench| {
        bench.venue().link_state() == LinkState::Up
    });
    assert_eq!(bench.starts(), 2);
    assert_eq!(bench.placed(), 1);
    assert_eq!(bench.doubts(), 1);
}

#[test]
fn a_wrong_hash_starts_nothing_and_waits_for_the_trader() {
    let mut bench = Bench::new("reference", json!({"binary_sha256": "0".repeat(64)}));
    assert!(bench.connect());
    bench.until("the refusal", |bench| !bench.runs());
    let trouble = bench.connector.trouble().unwrap();
    assert!(trouble.contains("SHA-256"), "{trouble}");
    bench.pass(60_000);
    bench.connector.revive(CHART);
    assert!(!bench.runs());
    bench.connector.revive_by_hand(CHART);
    assert!(bench.runs());
    bench.until("the second refusal", |bench| !bench.runs());
    assert_eq!(bench.starts(), 0);
}

#[test]
fn a_plugin_that_may_not_start_does_not() {
    let without = |change: fn(&mut PluginVenueConnector)| {
        let mut bench = Bench::new("reference", json!({}));
        change(&mut bench.connector);
        bench
    };
    let mut cases = vec![
        (
            "no grant",
            without(|it| it.grant = PluginVenueSettings::default()),
        ),
        ("not installed", without(|it| it.find = Box::new(|_| None))),
        (
            "another plugin",
            without(|it| it.id = "example-broker".to_owned()),
        ),
        (
            "no execution",
            without(|it| {
                let (mut manifest, folder) = (it.find)(REFERENCE_PLUGIN).unwrap();
                manifest.capabilities.clear();
                it.find = Box::new(move |_| Some((manifest.clone(), folder.clone())));
            }),
        ),
    ];
    let unreadable = without(|_| {});
    unreadable.dir.write("numbers/requests.json", "?");
    cases.push(("a number nobody can read", unreadable));
    for (case, mut bench) in cases {
        assert!(!bench.connect(), "{case}");
        assert!(bench.connector.trouble().is_some(), "{case}");
        assert!(bench.connector.has_ended(), "{case}");
        assert_eq!(bench.starts(), 0, "{case}");
    }

    let mut bench = Bench::new("reference", json!({}));
    let refusal = refuse_test_writes();
    assert!(!bench.connect(), "a number that cannot be stored");
    drop(refusal);
    assert_eq!(bench.starts(), 0);
}

/// Requests go on above what an earlier run stored, though the clock is behind it.
#[test]
fn a_clock_set_back_repeats_no_request() {
    let mut bench = Bench::new("linked", json!({}));
    let earlier = u64::try_from(NOW).unwrap() * 2;
    let document = json!({"version": 1, "last_request": earlier});
    bench
        .dir
        .write("numbers/requests.json", &document.to_string());
    assert!(bench.connect());
    let asked = |bench: &Bench| -> Option<u64> {
        let text = std::fs::read_to_string(bench.dir.join(ASKED)).ok()?;
        text.parse().ok()
    };
    bench.until("a request", |bench| asked(bench).is_some());
    assert!(asked(&bench).unwrap() > earlier);
    assert!(bench.runner().numbers.stored > earlier);
}

#[test]
fn half_a_minute_of_silence_ends_the_session_and_only_the_trader_starts_another() {
    let mut bench = Bench::new("mute", json!({}));
    assert!(bench.connect());
    bench.until_connected();
    let quiet = |bench: &Bench| bench.runner().live.as_ref().map_or(0, |live| live.quiet_ms);
    let before = quiet(&bench);
    // A window that stood still for an hour.
    bench.frame(3_600_000);
    assert_eq!(quiet(&bench), before + 1_000);
    while quiet(&bench) < 29_000 {
        bench.frame(1_000);
        assert_eq!(bench.ending(), None);
    }
    bench.frame(1_000);
    assert_eq!(bench.ending(), Some(Ending::Silent));
    bench.until("the end", |bench| !bench.runs());
    for _ in 0..20 {
        bench.frame(1_000);
        bench.connector.revive(CHART);
    }
    assert!(!bench.runs());
    assert!(bench.connector.trouble().unwrap().contains("30 s"));
    bench.connector.revive_by_hand(CHART);
    bench.until_connected();
    assert_eq!(bench.starts(), 2);
}

/// Each start may be a log-in at the broker.
#[test]
fn a_plugin_that_dies_at_once_again_and_again_waits_for_the_trader() {
    let mut bench = Bench::new("dies", json!({}));
    assert!(bench.connect());
    for start in 1..=5 {
        bench.until("its end", |bench| !bench.runs());
        assert_eq!(bench.starts(), start);
        bench.pass(2_000);
        bench.connector.revive(CHART);
        assert_eq!(bench.runs(), start < 5, "after start {start}");
    }
    let trouble = bench.connector.trouble().unwrap();
    assert!(trouble.contains("only when you ask"), "{trouble}");
    bench.connector.revive_by_hand(CHART);
    assert!(bench.runs());
}

/// Nothing asks for the account again, so a new session does, once.
#[test]
fn a_lost_account_line_gets_one_new_session() {
    for mode in ["loses_a_line", "names_no_account"] {
        one_new_session(mode);
    }
}

fn one_new_session(mode: &str) {
    let mut bench = Bench::new(mode, json!({}));
    assert!(bench.connect());
    let settled = |bench: &mut Bench, starts: usize| {
        bench.until("the new session", |bench| bench.starts() == starts);
        bench.until_connected();
        for _ in 0..10 {
            bench.frame(500);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(bench.runs());
        assert_eq!(bench.ending(), None);
        assert_eq!(bench.starts(), starts);
        assert!(bench.venue().entry_block().is_some());
    };
    settled(&mut bench, 2);
    bench.connector.revive_by_hand(CHART);
    assert_eq!(bench.ending(), Some(Ending::Renewal));
    settled(&mut bench, 3);
}

/// The trader may ask while all is well.
#[test]
fn a_line_said_again_is_not_lost_any_more() {
    let mut bench = Bench::new("says_it_again", json!({}));
    assert!(bench.connect());
    bench.runner().renewed = true;
    bench.until("both lines", |bench| bench.dir.join(ASKED).exists());
    for _ in 0..40 {
        bench.frame(5);
        std::thread::sleep(Duration::from_millis(5));
    }
    bench.connector.revive_by_hand(CHART);
    assert_eq!(bench.ending(), None);
    assert!(bench.runs());
}

/// What keeps a session that is to end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    Flatten,
    /// Something that the venue has yet to send, or to hear.
    Venue,
}

#[test]
fn an_exit_holds_the_end_until_it_is_answered_or_its_time_is_over() {
    for held in [Held::Flatten, Held::Venue] {
        for answered in [false, true] {
            holds_the_end(held, answered);
        }
    }
}

fn holds_the_end(held: Held, answered: bool) {
    let case = format!("{held:?}, answered {answered}");
    let mode = if answered { "answers" } else { "mute" };
    let mut bench = Bench::new(mode, json!({}));
    assert!(bench.connect());
    let mut link = Link(Arc::clone(bench.connector.runner.as_ref().unwrap()));
    let deadline = Instant::now() + PATIENCE;
    let mut heard = Vec::new();
    let session = loop {
        link.poll(&mut heard);
        let connected = heard.iter().find_map(|event| match event {
            ExecEvent::Connected { session, .. } => Some(*session),
            _ => None,
        });
        if let Some(session) = connected {
            break session;
        }
        assert!(Instant::now() < deadline, "{case}");
        std::thread::sleep(Duration::from_millis(5));
    };
    if held == Held::Flatten {
        let account = AccountName {
            login: 1,
            server: "example-demo".to_owned(),
            trade_mode: TradeMode::Demo,
        };
        let flatten = HostToPluginMsg::Flatten {
            account,
            request: 7,
            symbol: "WINZ26".to_owned(),
        };
        link.send(session, flatten);
    } else {
        link.hold_end(true);
    }
    bench.connector.begin_end();
    assert!(!bench.connector.has_ended(), "{case}");
    assert!(link.entry_block().is_some(), "{case}");
    if !answered {
        // Neither a clock set back nor one that jumps shortens the wait.
        let steps = [-5_000, 3_600_000, 1_000, 1_000, 1_000, 1_000, 999];
        let longer = (held == Held::Venue).then_some(1_000);
        for step in longer.into_iter().chain(steps) {
            bench.pass(step);
            for _ in 0..5 {
                assert!(!bench.connector.has_ended(), "{case}");
                assert!(link.takes_exits(), "{case}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        bench.pass(1);
    } else if held == Held::Venue {
        link.hold_end(false);
    }
    while !bench.connector.has_ended() {
        assert!(Instant::now() < deadline, "{case}");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!link.takes_exits(), "{case}");
    bench.connector.revive_by_hand(CHART);
    assert!(!bench.runs(), "{case}: ended for good");
}

/// Long two, with a close of one that rests at the broker, and a flatten that waits
/// for it.
fn with_a_waiting_flatten() -> Bench {
    let mut bench = Bench::trading(json!({}));
    bought(&mut bench, 2);
    bench.broker.hold(Hold::Closes, true);
    bench.venue().close(CloseAmount::Partial(Decimal::ONE));
    bench.until("the close", |bench| bench.placed() == 2);
    bench.venue().flatten();
    assert!(bench.venue().exit_waits());
    bench
}

fn bought(bench: &mut Bench, quantity: i64) {
    let quantity = Decimal::from(quantity);
    let entry = OrderIntent::market(Side::Buy, quantity);
    bench.venue().submit(entry);
    bench.until("the entry", |bench| bench.placed() == 1);
    fill_last(bench, quantity);
    bench.until("the position", |bench| {
        open(bench) == quantity && bench.venue().is_read() && bench.venue().in_flight() == 0
    });
}

/// The app's exit, turn by turn: what the trader was told.
fn wind_down(bench: &mut Bench) -> Vec<VenueEvent> {
    let deadline = Instant::now() + PATIENCE;
    let mut said = Vec::new();
    loop {
        bench.pass(5);
        let now_ms = bench.clock.load(Ordering::Relaxed);
        let venue = bench.venue.as_deref_mut().unwrap();
        if bench.connector.wind_down(venue, now_ms, &mut said) {
            return said;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn drops_an_exit(said: &[VenueEvent]) -> bool {
    said.contains(&VenueEvent::Notice(VenueNotice::ExitDropped))
}

#[test]
fn a_flatten_that_waits_goes_out_before_the_app_ends() {
    let mut bench = with_a_waiting_flatten();
    bench.broker.hold(Hold::Closes, false);
    fill_last(&mut bench, Decimal::ONE);
    let said = wind_down(&mut bench);
    assert!(!drops_an_exit(&said), "{said:?}");
    assert_eq!(bench.placed(), 3);
    assert!(!bench.venue().exit_waits());
}

#[test]
fn a_flatten_that_could_not_go_out_is_told_before_the_app_ends() {
    let mut bench = with_a_waiting_flatten();
    bench.dir.write(DIE, "");
    let said = wind_down(&mut bench);
    assert!(drops_an_exit(&said), "{said:?}");
    assert_eq!(bench.placed(), 2);
}

fn cuts_off(said: &[VenueEvent]) -> bool {
    let cut = |event: &VenueEvent| match event {
        VenueEvent::Rejected(RejectReason::Venue { message, .. }) => {
            message.to_string().contains(HALT_CUT_OFF)
        }
        _ => false,
    };
    said.iter().any(cut)
}

/// The switch has to read a contract that is not shown before it closes it.
#[test]
fn the_app_ends_after_the_kill_switch_closed_the_other_contract() {
    let symbols = json!({"symbols": {
        CHART: {"symbol": "WINZ26", "tick": "5"},
        "WDOFUT": {"symbol": "WDOF27", "tick": "0.5"}
    }});
    let mut bench = Bench::new("reference", symbols);
    assert!(bench.connect());
    bench.venue().set_symbol("WDOFUT");
    bench.until("an open gate", |bench| {
        bench.venue().entry_block().is_none()
    });
    bought(&mut bench, 1);
    bench.venue().set_symbol(CHART);
    bench.until("the contract shown", |bench| bench.venue().is_read());
    bench.venue().halt();
    let said = wind_down(&mut bench);
    assert_eq!(bench.placed(), 2, "{said:?}");
    assert!(!cuts_off(&said), "{said:?}");
}

/// An unanswered close would be in doubt in the next session.
#[test]
fn a_new_session_waits_for_the_answer_to_a_close() {
    let mut bench = Bench::trading(json!({}));
    bought(&mut bench, 1);
    bench.broker.hold(Hold::Orders, true);
    bench.venue().close(CloseAmount::All);
    bench.until("the close", |bench| bench.placed() == 2);
    bench.renew();
    for _ in 0..20 {
        bench.frame(50);
        assert!(bench.runner().takes_exits());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The plugin takes nothing once it was told to end.
#[test]
fn an_exit_pressed_while_a_session_ends_goes_out_in_the_next() {
    for kill in [false, true] {
        let mut bench = Bench::trading(json!({}));
        bought(&mut bench, 1);
        bench.renew();
        bench.frame(0);
        let events = if kill {
            bench.venue().halt()
        } else {
            bench.venue().flatten()
        };
        let refused = VenueEvent::Rejected(RejectReason::Blocked(SESSION_ENDING));
        let told = if kill {
            cuts_off(&events)
        } else {
            events.contains(&refused)
        };
        assert!(told, "kill {kill}: {events:?}");
        bench.until("the new session", |bench| {
            bench.starts() == 2 && bench.venue().is_read()
        });
        assert!(bench.venue().unclear_closes().is_empty(), "kill {kill}");
        if !kill {
            assert_eq!(bench.placed(), 1);
            bench.venue().flatten();
        }
        bench.until("a flat book", |bench| open(bench).is_zero());
        assert_eq!(bench.placed(), 2, "kill {kill}");
    }
}

#[test]
fn a_second_connector_waits_until_the_first_plugin_is_gone() {
    let mut bench = Bench::new("mute", json!({}));
    assert!(bench.connect());
    bench.until_connected();
    let grant = json!({"enabled": true, "symbols": {CHART: {"symbol": "WINZ26", "tick": "5"}}});
    let mut second = connector(&bench.dir, "mute", grant, &bench.clock);
    assert!(second.connect(CHART).is_none());
    assert!(second.trouble().unwrap().contains("still runs"));
    assert_eq!(bench.starts(), 1);

    // Dropped, the first ends its plugin behind it.
    bench.venue = None;
    bench.connector.let_go();
    let deadline = Instant::now() + PATIENCE;
    while second.connect(CHART).is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A full disk may not keep the trader in a position.
#[test]
fn a_number_that_cannot_be_stored_holds_entries_and_starts_but_no_exit() {
    let mut bench = Bench::trading(json!({}));
    let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(100));
    let events = bench.venue().submit(limit);
    let [VenueEvent::Placed(order)] = &events[..] else {
        panic!("{events:?}");
    };
    let id = order.id;
    bench.until("its report", |bench| bench.venue().is_acknowledged(id));

    let refusal = refuse_test_writes();
    bench.runner().numbers.stored = 0;
    bench.venue().cancel(id);
    bench.until("the cancel", |bench| {
        let requests = bench.broker.requests_received();
        (requests.iter()).any(|request| matches!(request, BrokerRequest::Cancel(_)))
    });
    assert_eq!(bench.venue().entry_block(), Some(NUMBER_NOT_STORED));
    let events = bench.venue().submit(buy());
    assert!(
        matches!(events[..], [VenueEvent::Rejected(_)]),
        "{events:?}"
    );
    assert_eq!(bench.placed(), 1);

    bench.kill();
    bench.pass(10_000);
    bench.connector.revive(CHART);
    assert!(!bench.runs());
    let trouble = bench.connector.trouble().unwrap();
    assert!(trouble.contains("cannot be stored"), "{trouble}");
    drop(refusal);
    bench.pass(10_000);
    bench.connector.revive(CHART);
    assert!(bench.runs());
    bench.until("an open gate", |bench| {
        bench.venue().entry_block().is_none()
    });
    assert_eq!(bench.starts(), 2);
}

/// The broker fills the order it received last, at the market.
fn fill_last(bench: &mut Bench, quantity: Decimal) {
    let requests = bench.broker.requests_received();
    let placed = requests.iter().rev().find_map(|request| match request {
        BrokerRequest::Place(id) => id.clone(),
        _ => None,
    });
    (bench.broker).fill(&placed.unwrap(), quantity, Decimal::from(168_000));
}

fn open(bench: &mut Bench) -> Decimal {
    let position = bench.venue().book().position();
    position.map_or(Decimal::ZERO, |position| position.quantity)
}

#[test]
fn a_close_and_a_flatten_leave_while_no_number_can_be_stored() {
    let mut bench = Bench::trading(json!({}));
    let two = Decimal::from(2);
    bench.venue().submit(OrderIntent::market(Side::Buy, two));
    bench.until("the entry", |bench| bench.placed() == 1);
    fill_last(&mut bench, two);
    bench.until("the position", |bench| {
        open(bench) == two && bench.venue().is_read() && bench.venue().in_flight() == 0
    });

    let _refusal = refuse_test_writes();
    bench.runner().numbers.stored = 0;
    bench.frame(2_000);
    assert_eq!(bench.venue().entry_block(), Some(NUMBER_NOT_STORED));
    bench.venue().close(CloseAmount::Partial(Decimal::ONE));
    bench.until("the close", |bench| bench.placed() == 2);
    fill_last(&mut bench, Decimal::ONE);
    bench.until("the rest", |bench| {
        open(bench) == Decimal::ONE && bench.venue().closes_in_flight() == 0
    });
    bench.venue().flatten();
    bench.until("a flat book", |bench| open(bench).is_zero());
    assert_eq!(bench.placed(), 3);
    assert_eq!(bench.starts(), 1);
}

/// The plugin waits 2 s for a cancel before it closes, and closes nothing once it was
/// told to end.
#[test]
fn a_flatten_pressed_before_the_end_closes_the_position() {
    let mut bench = Bench::trading(json!({}));
    let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(100));
    bench.venue().submit(limit);
    bench.until("the resting order", |bench| bench.placed() == 1);
    bench.broker.hold(Hold::Cancels, true);
    bench.venue().submit(buy());
    bench.until("the entry", |bench| bench.placed() == 2);
    fill_last(&mut bench, Decimal::ONE);
    bench.until("the position", |bench| {
        open(bench) == Decimal::ONE && bench.venue().is_read() && bench.venue().in_flight() == 0
    });
    bench.venue().flatten();
    bench.connector.begin_end();
    let deadline = Instant::now() + PATIENCE;
    while !bench.connector.has_ended() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(bench.placed(), 3);
    // Its last words waited for the venue.
    bench.frame(0);
    assert_eq!(bench.venue().link_state(), LinkState::Lost);
}

#[test]
fn an_account_counts_as_real_unless_the_grant_says_otherwise() {
    let mut bench = Bench::new("reference", json!({"treat_as_real": true}));
    assert!(bench.connect());
    bench.until("the state", |bench| bench.venue().is_read());
    let events = bench.venue().submit(buy());
    assert!(
        matches!(events[..], [VenueEvent::Rejected(_)]),
        "{events:?}"
    );
    assert_eq!(bench.venue().entry_block(), Some(MODE_REFUSED));
    assert_eq!(bench.placed(), 0);
}

#[test]
fn a_grant_for_real_accounts_reaches_the_venue() {
    let grant = json!({"treat_as_real": true, "allow_real_account": true});
    let mut bench = Bench::new("reference", grant);
    assert!(bench.connect());
    bench.until("the state", |bench| bench.venue().is_read());
    assert_eq!(bench.venue().entry_block(), None);
}

#[test]
fn a_mapping_ends_at_midnight_utc_after_its_day() {
    let day = CivilDate::from_ymd(2026, 12, 29);
    let end = mapping_ends_ms(day);
    assert_eq!(
        end,
        CivilDate::from_ymd(2026, 12, 30).start_ms(TzOffset::new(0))
    );
}

#[test]
fn no_two_runs_share_a_name() {
    let (one, other) = (new_run(NOW).unwrap(), new_run(NOW).unwrap());
    assert_ne!(one, other);
}

#[test]
fn a_chart_is_taken_only_live_mapped_unexpired_and_allowed_by_the_config() {
    let symbols = json!({
        CHART: {"symbol": "WINZ26", "tick": "5"},
        "OLD": {"symbol": "OLDZ26", "tick": "5", "until": "2020-01-01"},
    });
    let bench = Bench::new("reference", json!({"symbols": symbols}));
    let chart = |symbol, feed_routes, replay| ChartRoute {
        symbol,
        feed_routes,
        replay,
    };
    for (case, route, block) in [
        ("mapped", chart(CHART, true, false), None),
        ("replay", chart(CHART, true, true), Some(REPLAY_BLOCK)),
        ("misfit", chart(CHART, false, false), Some(MISFIT_BLOCK)),
        (
            "unmapped",
            chart("WDOFUT", true, false),
            Some(MapRefusal::Unmapped.sentence()),
        ),
        (
            "expired",
            chart("OLD", true, false),
            Some(MapRefusal::Expired.sentence()),
        ),
    ] {
        assert_eq!(bench.connector.route_block(route), block, "{case}");
    }
    assert!(!bench.dir.path().join(STARTS).exists(), "nothing started");
}

#[path = "plugin_venue_halt_tests.rs"]
mod halt;
#[path = "plugin_venue_stop_tests.rs"]
mod stop;
