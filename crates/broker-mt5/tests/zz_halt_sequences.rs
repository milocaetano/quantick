//! Every short sequence of presses, links, bridge restarts and log-ins around
//! a halt, over a bridge that keeps halts to their account and an older one.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::wire::EXEC_SCHEMA_VERSION;
use quantick_engine::Side;
use quantick_trading::{BrokerVenue, OrderIntent, TradingVenue, VenueEvent};
use serde_json::{Value, json};
use support::{LOGIN, MAGIC, Snapshot, account, dec, position, venue};

/// The last two differ from the first by login, and by server alone.
const ACCOUNTS: [(u64, &str); 3] = [
    (LOGIN, "Broker-DEMO"),
    (7, "Broker-DEMO"),
    (LOGIN, "Broker-REAL"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bridge {
    ByAccount,
    Older,
    /// It says login 0 while nobody is logged in.
    OlderZero,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Press,
    Down,
    /// The link is back, with the same bridge process or a new one.
    Up {
        same: bool,
    },
    LogIn(usize),
    /// Logged in elsewhere, and the app has not heard of it yet.
    Unheard(usize),
    LogOut,
}

const OPS: [Op; 9] = [
    Op::Press,
    Op::Down,
    Op::Up { same: true },
    Op::Up { same: false },
    Op::LogIn(0),
    Op::LogIn(1),
    Op::LogIn(2),
    Op::Unheard(1),
    Op::LogOut,
];

struct World {
    venue: Mt5Venue,
    bridge: FakeBridgeHandle,
    kind: Bridge,
    now: i64,
    up: bool,
    process: u32,
    on: Option<usize>,
    nets: [i64; 3],
    latched: bool,
    named: Vec<Value>,
    sweeps: Vec<usize>,
    /// What the rules say the halt is for.
    seen: Option<usize>,
    meant: Vec<usize>,
    first: bool,
    /// The app shows an account.
    shows: bool,
}

fn name(at: usize) -> Value {
    json!({"login": ACCOUNTS[at].0, "server": ACCOUNTS[at].1})
}

impl World {
    fn new(kind: Bridge, connected: bool) -> Self {
        let (venue, bridge) = venue();
        let mut world = Self {
            venue,
            bridge,
            kind,
            now: 1_800_000_000_000,
            up: false,
            process: 1,
            on: Some(0),
            nets: [2; 3],
            latched: false,
            named: Vec::new(),
            sweeps: Vec::new(),
            seen: None,
            meant: Vec::new(),
            first: false,
            shows: false,
        };
        if connected {
            world.act(Op::Up { same: true });
            world.tick();
        }
        world
    }

    fn act(&mut self, op: Op) {
        match op {
            Op::Press => {
                match self.seen {
                    Some(at) if !self.meant.contains(&at) => self.meant.push(at),
                    Some(_) => {}
                    None => self.first = true,
                }
                self.venue.halt();
            }
            Op::Down => self.down(),
            Op::Up { same } => {
                if self.up && same {
                    return;
                }
                self.down();
                self.process += u32::from(!same);
                self.up = true;
                let instance = format!("b{}", self.process);
                self.bridge.connect(&instance);
                self.bridge.push(&json!({
                    "type": "exec_hello", "schema": EXEC_SCHEMA_VERSION, "instance": instance,
                    "halts_by_account": self.kind == Bridge::ByAccount,
                }));
            }
            Op::LogIn(at) | Op::Unheard(at) => self.on = Some(at),
            Op::LogOut => self.on = None,
        }
        if !matches!(op, Op::Unheard(_)) {
            self.tick();
        }
    }

    fn down(&mut self) {
        if self.up {
            self.up = false;
            let _lost = self.bridge.take_sent();
            self.bridge.disconnect();
            self.venue.poll();
        }
    }

    /// One second: the bridge reads, sweeps and says its state.
    fn tick(&mut self) {
        self.now += 1_000;
        if self.up {
            self.venue.poll();
            self.read();
        }
        self.sweep();
        if self.up {
            self.state();
            self.venue.poll();
            self.shows = self.on.is_some();
            if let Some(at) = self.on {
                self.seen = Some(at);
                if std::mem::take(&mut self.first) && !self.meant.contains(&at) {
                    self.meant.push(at);
                }
            }
        }
        self.venue.tick(self.now);
    }

    fn read(&mut self) {
        for line in self.bridge.take_sent() {
            let mut reply = json!({"type": "reply", "id": line["id"], "retcode": null});
            match line["type"].as_str().unwrap() {
                "halt" if line["replay_only"] == true => reply["unknown"] = json!(true),
                "halt" => {
                    self.latched = true;
                    for named in line["accounts"].as_array().unwrap() {
                        if self.kind == Bridge::ByAccount && !self.named.contains(named) {
                            self.named.push(named.clone());
                        }
                    }
                    reply["halted"] = json!(true);
                    reply["durable"] = json!(true);
                }
                "resume" => {
                    self.latched = false;
                    self.named.clear();
                    reply["halted"] = json!(false);
                }
                "close" => {
                    self.nets[self.on.unwrap()] = 0;
                    reply = support::reply(line["id"].as_str().unwrap(), 10009, "done", 9_000);
                }
                _ => {}
            }
            self.bridge.push(&reply);
        }
    }

    fn sweep(&mut self) {
        let Some(at) = self.on else { return };
        let here = self.kind != Bridge::ByAccount || self.named.contains(&name(at));
        if self.latched && here && self.nets[at] != 0 {
            self.nets[at] = 0;
            self.sweeps.push(at);
        }
    }

    fn state(&self) {
        let mut state = Snapshot::new();
        match self.on {
            Some(at) => {
                state.account = account(ACCOUNTS[at].0, "demo", "exchange");
                state.account["server"] = json!(ACCOUNTS[at].1);
                if self.nets[at] != 0 {
                    state = state.position(position(77, "buy", self.nets[at], 125_000, MAGIC));
                }
            }
            None if self.kind == Bridge::OlderZero => {
                state.account = account(0, "demo", "exchange");
                state.account["server"] = json!("");
            }
            None => state.account = Value::Null,
        }
        let mut line = state.line();
        line["halted"] = json!(self.latched);
        if self.latched && self.kind == Bridge::ByAccount {
            line["halted_on"] = json!(self.named);
        }
        self.bridge.push(&line);
    }

    /// The first broken rule, if any.
    fn judge(&mut self, ops: &[Op]) -> Result<(), String> {
        for op in ops {
            let on_screen = self.up && self.shows && self.seen == self.on;
            let watched = self.on.filter(|_| on_screen);
            self.act(*op);
            if let (Op::Press, Some(at)) = (op, watched)
                && self.nets[at] != 0
            {
                return Err(format!("not closed on screen: {at}"));
            }
        }
        if self.meant.is_empty() && !self.first {
            return Ok(());
        }
        self.act(Op::Up { same: true });
        for at in [1, 0, 2, 1] {
            self.act(Op::LogIn(at));
            self.sweeps.clear();
            self.nets[at] = 2;
            for _ in 0..4 {
                self.tick();
            }
            let (meant, swept) = (self.meant.contains(&at), !self.sweeps.is_empty());
            let note = self.venue.kill_bridge().note.unwrap_or_default();
            if meant && self.nets[at] != 0 {
                return Err(format!(
                    "on {at} not closed, meant {:?}, {note:?}",
                    self.meant
                ));
            }
            let older = self.kind != Bridge::ByAccount && note.contains("older bridge");
            if !meant && swept && !older {
                return Err(format!("on {at} closed, meant {:?}, {note:?}", self.meant));
            }
            for other in self.meant.iter().filter(|other| **other != at) {
                let whose = format!("{} at {}", ACCOUNTS[*other].0, ACCOUNTS[*other].1);
                if !note.contains(&whose) {
                    return Err(format!("on {at} does not name {whose}: {note:?}"));
                }
            }
            if self.kind == Bridge::ByAccount && self.meant == [at] && !note.is_empty() {
                return Err(format!("on {at} says {note:?}"));
            }
            let entry = self.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
            if !matches!(entry[..], [VenueEvent::Rejected(_)]) {
                return Err(format!("on {at} takes an entry: {entry:?}"));
            }
            if !meant && !swept {
                self.venue.flatten();
                self.tick();
                self.tick();
                if self.nets[at] != 0 {
                    return Err(format!("on {at} an exit is not sent"));
                }
            }
        }
        Ok(())
    }
}

fn every_sequence(kind: Bridge) {
    let (mut wrong, mut cases) = (Vec::new(), 0);
    for connected in [true, false] {
        for number in 0..OPS.len().pow(4) {
            let ops: Vec<Op> = (0..4)
                .map(|place| OPS[number / OPS.len().pow(place) % OPS.len()])
                .collect();
            if !ops.contains(&Op::Press) {
                continue;
            }
            cases += 1;
            let judged = World::new(kind, connected).judge(&ops);
            if let Err(why) = judged {
                wrong.push(format!("{kind:?}, connected {connected}, {ops:?}: {why}"));
            }
        }
    }
    let mut shown = Vec::new();
    for class in [
        "not closed",
        "closed, meant",
        "does not name",
        "says",
        "takes an entry",
        "is not sent",
    ] {
        let of: Vec<_> = wrong.iter().filter(|why| why.contains(class)).collect();
        shown.push(format!("== {} {class}", of.len()));
        shown.extend(of.into_iter().take(12).cloned());
    }
    assert!(
        wrong.is_empty(),
        "{} of {cases}:\n{}",
        wrong.len(),
        shown.join("\n")
    );
}

#[test]
fn every_sequence_with_a_bridge_that_keeps_halts_to_their_account() {
    every_sequence(Bridge::ByAccount);
}

#[test]
fn every_sequence_with_an_older_bridge() {
    every_sequence(Bridge::Older);
}

#[test]
fn every_sequence_with_an_older_bridge_that_says_login_zero() {
    every_sequence(Bridge::OlderZero);
}

/// Pressed before any account was seen, and the chart holding the broker is
/// closed and opened again before anyone logs in.
#[test]
fn a_press_before_any_account_is_said_to_be_lost_when_the_venue_is_built_again() {
    let mut world = World::new(Bridge::ByAccount, false);
    world.act(Op::LogOut);
    world.act(Op::Up { same: true });
    world.act(Op::Press);
    world.tick();
    let kept = world.venue.kill_bridge().accounts;
    let (venue, bridge) = venue();
    (world.venue, world.bridge, world.up) = (venue, bridge, false);
    world.venue.hold_halt(&kept);
    world.act(Op::Up { same: true });
    world.act(Op::LogIn(0));
    for _ in 0..3 {
        world.tick();
    }
    let note = world.venue.kill_bridge().note.unwrap_or_default();
    // Accepted: the first log-in is not closed, and that is said.
    assert_eq!(world.nets[0], 2);
    assert!(note.contains("an account that is not known"), "{note}");
}
