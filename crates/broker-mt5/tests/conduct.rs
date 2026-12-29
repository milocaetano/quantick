//! The rules every broker venue keeps (`quantick_trading::conduct`), run on
//! the MetaTrader venue: once with a link back to the same bridge process,
//! which is asked again for the answers it gave, and once with a new one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_trading::BrokerVenue;
use quantick_trading::conduct::{self, Desk, Place, Sent};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use support::{AutoBroker, LOGIN, MAGIC, Snapshot, account, connected, log_in, order};

/// The venue over the fake bridge, with a broker that fills at once.
struct Terminal {
    venue: Mt5Venue,
    bridge: FakeBridgeHandle,
    broker: AutoBroker,
    /// The bridge comes back as the same process.
    same_process: bool,
    connections: u32,
    now: i64,
    place: Place,
    sent: Vec<Sent>,
    /// How many of the bridge's undrained lines are in `sent` already.
    noted: usize,
    /// The lost orders that turned up, as the bridge lists them.
    shown: Vec<Value>,
}

impl Terminal {
    fn new(same_process: bool) -> Self {
        let (venue, bridge) = connected();
        Self {
            venue,
            bridge,
            broker: AutoBroker::new(100),
            same_process,
            connections: 1,
            now: 0,
            place: Place::Home,
            sent: Vec::new(),
            noted: 0,
            shown: Vec::new(),
        }
    }

    /// List what was sent since the last call, and confirm each watch.
    fn note(&mut self) {
        let lines = self.bridge.sent();
        for line in lines.iter().skip(self.noted) {
            let volume = || -> Decimal { line["volume"].as_str().unwrap().parse().unwrap() };
            let id = line["id"].as_str().unwrap();
            match line["type"].as_str().unwrap() {
                "watch" => {
                    let watched = json!({"type": "reply", "id": id, "retcode": null});
                    self.bridge.push(&watched);
                }
                // The bridge never executes one of these: it only repeats an
                // answer it gave before.
                _ if line["replay_only"] == true => {}
                "submit" => self.sent.push(Sent::Entry {
                    tag: id.to_owned(),
                    quantity: volume(),
                }),
                "close" => self.sent.push(Sent::Close(volume())),
                "cancel" => self.sent.push(Sent::Cancel),
                other => panic!("a {other} is no part of the conduct"),
            }
        }
        self.noted = lines.len();
    }

    /// Whatever was sent and is not answered yet never will be.
    fn drain(&mut self) {
        self.note();
        self.bridge.take_sent();
        self.noted = 0;
    }

    /// `ms` later the venue reads what the bridge said.
    fn read(&mut self, ms: i64) {
        self.now += ms;
        self.venue.poll();
        self.venue.tick(self.now);
        self.note();
    }

    /// What the bridge says of the place it is at, but for the home account's
    /// own position and orders.
    fn empty_state(&self) -> Snapshot {
        let mut state = Snapshot::new();
        match self.place {
            Place::Home => {}
            Place::OtherSymbol => state.symbol = "WDOF27".to_owned(),
            Place::OtherLogin => state.account = account(LOGIN + 1, "demo", "exchange"),
            Place::OtherServer => state.account["server"] = json!("Broker-2"),
        }
        state
    }

    fn push(&mut self, state: &Value) {
        self.bridge.push(state);
        self.read(100);
    }
}

impl Desk for Terminal {
    fn venue(&mut self) -> &mut dyn BrokerVenue {
        &mut self.venue
    }

    fn answer(&mut self) {
        assert_eq!(self.place, Place::Home, "the broker fills at home only");
        self.note();
        self.broker.settle(&self.bridge);
        self.noted = 0;
        self.read(100);
    }

    fn lose_answers(&mut self) {
        for _ in 0..8 {
            self.state();
            self.read(900);
        }
    }

    fn state(&mut self) {
        self.drain();
        if self.place == Place::Home {
            self.broker.settle(&self.bridge);
            self.read(100);
        } else {
            self.push(&self.empty_state().line());
        }
    }

    fn show(&mut self, tag: &str) {
        let ticket = 501 + self.shown.len() as u64;
        let mut line = order(ticket, "buy", "limit", 1, 100, MAGIC);
        line["comment"] = json!(tag);
        self.shown.push(line);
        let state = self.shown.iter().cloned();
        let state = state.fold(self.empty_state(), Snapshot::order);
        self.push(&state.line());
    }

    fn cut(&mut self) {
        self.drain();
        self.bridge.disconnect();
        self.read(100);
    }

    fn restore(&mut self) {
        self.connections += u32::from(!self.same_process);
        self.bridge.connect(&format!("bridge-{}", self.connections));
        self.read(100);
        self.state();
    }

    fn go(&mut self, to: Place) {
        self.drain();
        let accounts = [Place::OtherLogin, Place::OtherServer];
        let logs_in = accounts.contains(&to) || accounts.contains(&self.place);
        self.place = to;
        let state = self.empty_state();
        if logs_in {
            log_in(&mut self.venue, &self.bridge, &state);
        } else {
            self.venue.set_symbol(&state.symbol);
        }
        self.state();
    }

    fn sent(&mut self) -> Vec<Sent> {
        self.note();
        std::mem::take(&mut self.sent)
    }
}

fn on_both(rule: fn(&mut dyn Desk)) {
    for same_process in [true, false] {
        println!("the same bridge process comes back: {same_process}");
        rule(&mut Terminal::new(same_process));
    }
}

#[test]
fn a_submit_sends_one_order_once() {
    on_both(conduct::a_submit_sends_one_order_once);
}

#[test]
fn an_order_without_an_answer_is_named_and_blocks_entries() {
    on_both(conduct::an_order_without_an_answer_is_named_and_blocks_entries);
}

#[test]
fn a_cancel_is_not_held_by_a_doubt() {
    on_both(conduct::a_cancel_is_not_held_by_a_doubt);
}

#[test]
fn a_close_and_a_flatten_are_not_held_by_a_doubt() {
    on_both(conduct::a_close_and_a_flatten_are_not_held_by_a_doubt);
}

#[test]
fn a_state_settles_a_doubt_only_by_showing_it() {
    on_both(conduct::a_state_settles_a_doubt_only_by_showing_it);
}

#[test]
fn an_acknowledgement_frees_only_the_list_it_was_shown() {
    on_both(conduct::an_acknowledgement_frees_only_the_list_it_was_shown);
}

#[test]
fn a_doubt_holds_only_its_own_symbol_and_account() {
    on_both(conduct::a_doubt_holds_only_its_own_symbol_and_account);
}

#[test]
fn closes_sent_together_never_exceed_the_position() {
    on_both(conduct::closes_sent_together_never_exceed_the_position);
}
