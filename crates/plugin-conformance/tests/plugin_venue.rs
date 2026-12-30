//! The application's plugin venue as the core of the scenarios: against a real
//! process, it is what decides what `fake-exec-plugin` is sent.
//!
//! It runs every scenario that any core can take.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use quantick_broker_plugin::machine::{LINK_DOWN, MODE_REFUSED, NO_STATE, WAIT_MS};
use quantick_broker_plugin::{
    ExecEvent, ExecLink, ExecSymbols, MappedSymbol, PluginVenue, PluginVenueConfig,
};
use quantick_plugin_conformance::scenarios::ALL;
use quantick_plugin_conformance::{
    Broker, BrokerRequest, Driver, ENTRY_SIZE, Failure, FakeBroker, Goodbye, Hold, Limits, Market,
    PluginCommand, Run, Session,
};
use quantick_plugin_protocol::{HostToPluginMsg, OrderSide};
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{BrokerVenue, LinkState, OrderId, OrderIntent, TradingVenue, VenueEvent};
use serde_json::json;

mod scratch {
    quantick_test_support::scratch!();
}
use scratch::ScratchDir;

/// How often the driver pings, as the real session does by itself.
const PING_EVERY_MS: u64 = 2_000;

#[derive(Default)]
struct Wire {
    sent: VecDeque<(u64, HostToPluginMsg)>,
    heard: Vec<ExecEvent>,
}

struct WireLink(Arc<Mutex<Wire>>);

impl ExecLink for WireLink {
    fn send(&mut self, session: u64, message: HostToPluginMsg) {
        self.0.lock().unwrap().sent.push_back((session, message));
    }

    fn poll(&mut self, out: &mut Vec<ExecEvent>) {
        out.append(&mut self.0.lock().unwrap().heard);
    }
}

/// A [`PluginVenue`] on a conformance [`Session`].
struct VenueDriver {
    venue: PluginVenue,
    wire: Arc<Mutex<Wire>>,
    session: Session,
    market: Market,
    number: u64,
    /// Whether the session still runs.
    alive: bool,
    /// How many of the session's messages the venue has heard.
    heard: usize,
    pinged_ms: u64,
    pings: u64,
    /// While set, nothing is asked of the plugin that it would answer.
    quiet: bool,
    /// How far the venue's clock is ahead of the real one.
    ahead_ms: u64,
    /// The venue's own number of each order it sent.
    orders: BTreeMap<String, OrderId>,
}

fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(now.as_millis()).unwrap()
}

impl VenueDriver {
    fn launch(command: &PluginCommand, market: Market) -> Result<Self, Failure> {
        let mapped = |symbol: &String| {
            let to = MappedSymbol {
                symbol: symbol.clone(),
                until_ms: None,
            };
            (symbol.clone(), to)
        };
        let config = PluginVenueConfig {
            run: "k7f2".to_owned(),
            symbols: ExecSymbols::from([mapped(&market.symbol), mapped(&market.other)]),
            treat_as_real: false,
            allow_real_account: false,
            max_price_gap_percent: None,
        };
        let wire = Arc::new(Mutex::new(Wire::default()));
        let link = Box::new(WireLink(Arc::clone(&wire)));
        let mut driver = Self {
            venue: PluginVenue::new(config, &market.symbol, link),
            wire,
            session: Session::launch(command)?,
            market,
            number: 0,
            alive: true,
            heard: 0,
            pinged_ms: 0,
            pings: 0,
            quiet: false,
            ahead_ms: 0,
            orders: BTreeMap::new(),
        };
        driver.connected()?;
        Ok(driver)
    }

    fn connected(&mut self) -> Result<(), Failure> {
        (self.alive, self.heard) = (true, 0);
        self.number += 1;
        let hello = ExecEvent::Connected {
            session: self.number,
            execution: self.session.execution().clone(),
        };
        self.wire.lock().unwrap().heard.push(hello);
        self.pump(now_ms())
    }

    /// The session has ended: nothing the venue does now may reach a plugin.
    fn disconnected(&mut self) -> Result<(), Failure> {
        self.alive = false;
        self.wire
            .lock()
            .unwrap()
            .heard
            .push(ExecEvent::Disconnected);
        self.pump(now_ms())
    }

    /// The number of the flatten just pressed.
    fn flattened(&mut self) -> Result<u64, Failure> {
        found(&self.flush()?, |message| match message {
            HostToPluginMsg::Flatten { request, .. } => Some(*request),
            _ => None,
        })
    }

    /// Carry what the venue sent to the plugin, and return it.
    fn flush(&mut self) -> Result<Vec<HostToPluginMsg>, Failure> {
        let queued = std::mem::take(&mut self.wire.lock().unwrap().sent);
        let mut sent = Vec::new();
        for (session, message) in queued {
            if self.alive && session == self.number {
                self.session.send(&message)?;
                sent.push(message);
            }
        }
        Ok(sent)
    }
}

/// The one thing `pick` finds in what a call sent.
fn found<T>(
    sent: &[HostToPluginMsg],
    pick: impl Fn(&HostToPluginMsg) -> Option<T>,
) -> Result<T, Failure> {
    let last = sent.iter().rev().find_map(pick);
    last.ok_or_else(|| Failure::Broken(format!("the venue sent {sent:?} instead")))
}

impl Driver for VenueDriver {
    fn session(&self) -> &Session {
        &self.session
    }

    fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    fn watch(&mut self, symbol: &str) -> Result<u64, Failure> {
        self.venue.set_symbol(symbol);
        self.venue.refresh();
        found(&self.flush()?, |message| match message {
            HostToPluginMsg::ExecSnapshotRequest { request, .. } => Some(*request),
            _ => None,
        })
    }

    fn enter(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        // The scenario saw the message that opens the gate; the venue may still be
        // reading the position after it.
        let deadline = self.session.deadline();
        while let Some(sentence) = self.venue.entry_block() {
            if sentence == MODE_REFUSED {
                return Err(Failure::Broken(sentence.to_owned()));
            }
            if Instant::now() >= deadline {
                return Err(Failure::Timeout(format!("an entry: {sentence}")));
            }
            self.session.pump(Duration::from_millis(5))?;
            self.pump(now_ms())?;
        }
        let side = match side {
            OrderSide::Buy => quantick_engine::Side::Buy,
            OrderSide::Sell => quantick_engine::Side::Sell,
        };
        let intent = OrderIntent::limit(side, ENTRY_SIZE, self.market.price(ticks));
        let events = self.venue.submit(intent);
        let [VenueEvent::Placed(order)] = events.as_slice() else {
            return Err(Failure::Broken(format!("the entry: {events:?}")));
        };
        let id = found(&self.flush()?, |message| match message {
            HostToPluginMsg::OrderPlace(order) => Some(order.id.clone()),
            _ => None,
        })?;
        self.orders.insert(id.clone(), order.id);
        Ok(id)
    }

    fn cancel(&mut self, id: &str) -> Result<u64, Failure> {
        let events = self.venue.cancel(self.orders[id]);
        assert!(events.is_empty(), "the cancel: {events:?}");
        found(&self.flush()?, |message| match message {
            HostToPluginMsg::OrderCancel { request, .. } => Some(*request),
            _ => None,
        })
    }

    fn flatten(&mut self) -> Result<u64, Failure> {
        // The scenario saw the answer to the flatten before; the venue may still be
        // reading the position after it, and would let this one wait for that.
        let deadline = self.session.deadline();
        while self.venue.closes_in_flight() > 0 {
            if Instant::now() >= deadline {
                return Err(Failure::Timeout("the exit before this one".to_owned()));
            }
            self.session.pump(Duration::from_millis(5))?;
            self.pump(now_ms())?;
        }
        self.venue.flatten();
        self.flattened()
    }

    fn halt(&mut self) -> Result<u64, Failure> {
        self.venue.halt();
        self.flattened()
    }

    fn pump(&mut self, now_ms: u64) -> Result<(), Failure> {
        let fresh = self.session.messages().get(self.heard..).unwrap_or(&[]);
        self.heard += fresh.len();
        let heard = fresh.iter().cloned().map(Box::new).map(ExecEvent::Message);
        self.wire.lock().unwrap().heard.extend(heard);
        let time = i64::try_from(now_ms + self.ahead_ms).unwrap();
        self.venue.clock(time);
        self.venue.poll();
        self.venue.tick(time);
        self.flush()?;
        if self.alive && !self.quiet && now_ms.saturating_sub(self.pinged_ms) >= PING_EVERY_MS {
            self.pinged_ms = now_ms;
            self.pings += 1;
            self.session
                .send(&HostToPluginMsg::Ping { seq: self.pings })?;
        }
        Ok(())
    }

    fn end(&mut self, goodbye: Goodbye) -> Result<(), Failure> {
        self.session.leave(goodbye)?;
        self.disconnected()
    }

    fn restart(&mut self) -> Result<(), Failure> {
        self.session.restart()?;
        self.disconnected()?;
        self.connected()
    }
}

/// The venue on a plugin of its own, trading at `broker`.
fn launch(dir: &ScratchDir, broker: &FakeBroker) -> VenueDriver {
    let config = json!({"broker": broker.port()});
    let command = PluginCommand {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake-exec-plugin")),
        args: Vec::new(),
        plugin_id: "fake-exec-plugin".to_owned(),
        config: Some(dir.write("plugin.json", &config.to_string())),
        dir: dir.path().to_path_buf(),
        deadline: Duration::from_secs(20),
        quiet: Duration::from_millis(250),
        limits: Limits::default(),
    };
    VenueDriver::launch(&command, broker.market()).unwrap()
}

/// Run the scenario `name` with the venue as its core.
fn run(name: &str) -> VenueDriver {
    let (driver, outcome) = outcome_of(name);
    if let Err(failure) = outcome {
        panic!("{name}: {failure}");
    }
    driver
}

fn outcome_of(name: &str) -> (VenueDriver, Result<(), Failure>) {
    let scenario = ALL.iter().find(|scenario| scenario.name == name);
    let Run::Core(run) = scenario.expect("a scenario of this name").run else {
        panic!("{name} is not for every core");
    };
    let dir = ScratchDir::new(name);
    let mut broker = FakeBroker::start().unwrap();
    let mut driver = launch(&dir, &broker);
    let outcome = run(&mut driver, &mut broker);
    (driver, outcome)
}

macro_rules! pass {
    ($($name:ident)*) => {
        $(#[test]
        fn $name() {
            run(stringify!($name));
        })*

        /// Those that pass from end to end.
        const PASS: &[&str] = &[$(stringify!($name)),*];
    };
}

pass! {
    cancel_passes_waiting_entries
    flatten_passes_waiting_entries
    foreign_order_is_left_alone
    flatten_is_per_symbol
    flatten_leaves_the_orders_of_another_symbol
    flatten_buys_back_a_short
    flatten_closes_what_is_open_after_its_cancels
    flatten_waits_two_seconds_for_its_cancels
    flatten_cancels_a_resting_close
    flatten_order_keeps_its_id
    unanswered_close_is_unknown
    lagging_position_is_said
    flatten_leaves_the_part_an_earlier_close_covers
    flatten_closes_what_an_old_close_left
    unknown_position_is_said
    lost_link_ends_a_position
    account_change_stops_a_flatten
}

#[test]
fn every_scenario_for_any_core_is_run_here() {
    let apart = [
        "end_of_file_sends_nothing",
        "shutdown_sends_nothing",
        "account_change_refuses_requests",
    ];
    let core = ALL.iter().filter(|one| matches!(one.run, Run::Core(_)));
    let missing: Vec<&str> = (core.map(|one| one.name))
        .filter(|name| !PASS.contains(name) && !apart.contains(name))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// The last thing it does is an entry on an account that is no demo any more. This
/// venue refuses that, and nothing before it may fail.
#[test]
fn account_change_refuses_requests() {
    let (_, outcome) = outcome_of("account_change_refuses_requests");
    assert!(
        matches!(&outcome, Err(Failure::Broken(why)) if why == MODE_REFUSED),
        "{outcome:?}"
    );
}

/// After the core left, the entries nobody answered are in doubt, all three.
fn leaves_three_in_doubt(name: &str) {
    let driver = run(name);
    let doubts = driver.venue.reconcile().mismatches;
    assert_eq!(doubts.len(), 3, "{doubts:?}");
}

#[test]
fn end_of_file_sends_nothing() {
    leaves_three_in_doubt("end_of_file_sends_nothing");
}

#[test]
fn shutdown_sends_nothing() {
    leaves_three_in_doubt("shutdown_sends_nothing");
}

impl VenueDriver {
    /// Hear the plugin until the venue is as wanted.
    fn wait_until(&mut self, what: &str, ready: impl Fn(&PluginVenue) -> bool) {
        let deadline = self.session.deadline();
        while !ready(&self.venue) {
            assert!(Instant::now() < deadline, "{what} never came");
            self.session.pump(Duration::from_millis(5)).unwrap();
            self.pump(now_ms()).unwrap();
        }
    }

    fn in_doubt(&self) -> Vec<String> {
        let listed = self.venue.reconcile().mismatches.into_iter();
        let tag = |kind| match kind {
            MismatchKind::OrderInDoubt { tag, .. } => Some(tag),
            _ => None,
        };
        listed.filter_map(|line| tag(line.kind)).collect()
    }
}

/// A plugin that says nothing for 6 s is lost, with its connection still open. One
/// word shows that it is there, and only a new snapshot lets an entry out again.
#[test]
fn a_silent_plugin_is_lost_until_it_speaks_and_is_read_again() {
    let dir = ScratchDir::new("a_silent_plugin");
    let mut broker = FakeBroker::start().unwrap();
    let mut driver = launch(&dir, &broker);
    let symbol = broker.market().symbol;
    driver.watch(&symbol).unwrap();
    driver.wait_until("the gate", |venue| venue.entry_block().is_none());

    broker.hold(Hold::Orders, true);
    driver.quiet = true;
    let id = driver.enter(OrderSide::Buy, -10).unwrap();
    // What was said before the silence is still heard first.
    for _ in 0..50 {
        driver.session.pump(Duration::from_millis(5)).unwrap();
    }
    for _ in 0..2 {
        driver.ahead_ms += u64::try_from(WAIT_MS).unwrap();
        driver.pump(now_ms()).unwrap();
    }
    assert_eq!(driver.venue.link_state(), LinkState::Lost);
    assert_eq!(driver.in_doubt(), std::slice::from_ref(&id));
    assert_eq!(driver.venue.entry_block(), Some(LINK_DOWN));
    let refused = driver.venue.submit(OrderIntent::limit(
        quantick_engine::Side::Buy,
        ENTRY_SIZE,
        broker.market().price(-10),
    ));
    assert!(
        matches!(refused.as_slice(), [VenueEvent::Rejected(_)]),
        "{refused:?}"
    );

    driver.quiet = false;
    driver.wait_until("a word", |venue| venue.entry_block() != Some(LINK_DOWN));
    assert_eq!(driver.venue.entry_block(), Some(NO_STATE), "not read yet");
    driver.wait_until("a fresh read", BrokerVenue::is_read);
    assert_eq!(driver.venue.link_state(), LinkState::Up);

    broker.hold(Hold::Orders, false);
    driver.wait_until("the held order", |venue| {
        venue.entry_block().is_none() && venue.working_orders().len() == 1
    });
    assert!(driver.in_doubt().is_empty());
    let placed = broker.requests_received();
    assert_eq!(placed, [BrokerRequest::Place(Some(id))], "sent once");
}
