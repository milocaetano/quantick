//! A terminal and an exchange behind the fake bridge that can fail as the real
//! ones do: orders refused, timed out and sent late, filled in parts, dropped,
//! answers lost with the link, a position read just before a fill.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::{BTreeMap, VecDeque};

use quantick_broker_mt5::fake::FakeBridgeHandle;
use rust_decimal::Decimal;
use serde_json::{Value, json};

pub const SYMBOL: &str = "WINZ26";
/// Never traded here, only looked at.
pub const OTHER: &str = "WDOZ26";
pub const MAGIC: u64 = 7_710_001;

/// What the terminal answers to the next order or close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Accept,
    Refuse,
    /// The bridge cannot read the account: nothing is sent.
    Unread,
    /// 10012: nobody knows. It goes out this many milliseconds later, or never.
    Timeout(Option<i64>),
}

#[derive(Debug, Clone)]
pub struct Queued {
    pub ticket: u64,
    /// Bought positive, sold negative: what is not filled yet.
    pub left: i64,
    pub kind: String,
    pub close: bool,
}

pub struct Exchange {
    pub bridge: FakeBridgeHandle,
    pub now: i64,
    pub net: i64,
    pub position: u64,
    pub price: i64,
    pub trade_mode: &'static str,
    pub answers: VecDeque<Answer>,
    pub queue: Vec<Queued>,
    /// The session is broken: what the bridge says reaches nobody.
    pub mute: bool,
    pub logged_out: bool,
    /// Another login, flat and without history, is in.
    pub other_login: bool,
    /// What that login holds, bought at 10000.
    pub theirs: i64,
    /// The own position line does not read.
    pub garbled: bool,
    /// It just logged in and lists nothing yet.
    pub hidden: bool,
    /// The newest deals are not in the terminal's list yet.
    pub withhold: bool,
    /// What the account holds on the other asset, never traded here.
    pub other_net: i64,
    /// Average entry, and the points every close made: what a day must count.
    pub average: Decimal,
    pub realised: Decimal,
    pub log: Vec<String>,
    /// Closes that opened the other side with nothing to excuse them.
    pub crossed: Vec<String>,
    /// A press or an event on its own can cross a close already sent.
    pub excused: bool,
    halted: bool,
    watching: Option<String>,
    tickets: u64,
    /// Sent and not read by the bridge yet.
    inbox: VecDeque<Value>,
    late: Vec<(i64, i64, bool)>,
    cache: BTreeMap<String, Value>,
    deals: Vec<Value>,
    deals_sent: usize,
    closed: Vec<(u64, &'static str)>,
}

impl Exchange {
    pub fn new(bridge: FakeBridgeHandle, net: i64, trade_mode: &'static str) -> Self {
        Self {
            bridge,
            now: 0,
            net,
            position: 77,
            price: 10_000,
            trade_mode,
            answers: VecDeque::new(),
            queue: Vec::new(),
            mute: false,
            logged_out: false,
            other_login: false,
            theirs: 0,
            garbled: false,
            hidden: false,
            withhold: false,
            other_net: 0,
            average: Decimal::from(10_000),
            realised: Decimal::ZERO,
            log: Vec::new(),
            crossed: Vec::new(),
            excused: false,
            halted: false,
            watching: None,
            tickets: 900,
            inbox: VecDeque::new(),
            late: Vec::new(),
            cache: BTreeMap::new(),
            deals: Vec::new(),
            deals_sent: 0,
            closed: Vec::new(),
        }
    }

    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }

    /// Nothing of this side is left to happen.
    pub fn quiet(&self) -> bool {
        self.queue.is_empty() && self.late.is_empty() && self.inbox.is_empty()
    }

    // --- the bridge ---------------------------------------------------------

    pub fn accept(&mut self) {
        self.accept_at_most(usize::MAX);
    }

    /// How many closes came in so far, all of them answered.
    pub fn closes(&mut self) -> usize {
        self.accept();
        let log = self.log.iter();
        log.filter(|line| line.starts_with("close")).count()
    }

    /// All that came in so far, answered.
    pub fn accepted(&mut self) -> &[String] {
        self.accept();
        &self.log
    }

    /// Read what was sent and answer the oldest `most` of it.
    pub fn accept_at_most(&mut self, most: usize) {
        self.inbox.extend(self.bridge.take_sent());
        for _ in 0..most {
            let Some(request) = self.inbox.pop_front() else {
                return;
            };
            self.answer(&request);
        }
    }

    fn answer(&mut self, request: &Value) {
        let id = request["id"].as_str().unwrap().to_owned();
        let mut line = if let Some(known) = self.cache.get(&id) {
            known.clone()
        } else if request["replay_only"] == true {
            json!({"retcode": null, "unknown": true, "error": "never received: not executed"})
        } else {
            self.execute(request)
        };
        line["type"] = json!("reply");
        line["id"] = json!(id.clone());
        self.cache.insert(id, line.clone());
        if !self.mute {
            self.bridge.push(&line);
        }
    }

    fn done(ticket: u64) -> Value {
        json!({
            "retcode": 10009, "comment": "done", "order": ticket, "deal": 0,
            "volume": "0", "price": "0", "cached": false,
        })
    }

    /// The bridge's own look at the account a request names.
    fn over_account(&mut self, kind: &str, request: &Value) -> Option<Value> {
        let meant = request.get("account")?;
        let login = if self.other_login { 7 } else { 1_234_567 };
        let here = json!({"login": login, "server": "Broker-1"});
        if !self.logged_out && *meant == here {
            return None;
        }
        self.log.push(format!("{kind} refused over the account"));
        let (code, here) = if self.logged_out {
            ("account.unread", Value::Null)
        } else {
            ("account.other", here)
        };
        Some(json!({"retcode": null, "code": code, "error": "not executed", "logged_in": here}))
    }

    fn execute(&mut self, request: &Value) -> Value {
        let kind = request["type"].as_str().unwrap().to_owned();
        match kind.as_str() {
            "watch" => {
                let watching = request["symbol"].as_str().map(str::to_owned);
                if watching != self.watching {
                    self.closed.clear();
                    self.deals_sent = 0;
                }
                self.watching = watching;
                return json!({"retcode": null});
            }
            "halt" => {
                self.halted = true;
                return json!({"retcode": null, "durable": true, "halted": true});
            }
            "resume" => {
                self.halted = false;
                return json!({"retcode": null, "halted": false});
            }
            "submit" | "close" | "cancel" => {}
            _ => return Self::done(0),
        }
        if let Some(refused) = self.over_account(&kind, request) {
            return refused;
        }
        if self.other_login {
            let theirs = kind != "close" || request["position"] == 55;
            let whose = if theirs {
                "on another login"
            } else {
                "came too late"
            };
            self.log.push(format!("{kind} {whose}"));
            return json!({"retcode": 10006, "comment": "Request rejected", "order": 0});
        }
        if kind == "submit" && request["symbol"] != SYMBOL {
            self.log.push("WRONG ASSET".to_owned());
            return json!({"retcode": 10006, "comment": "Request rejected", "order": 0});
        }
        if request["expires_ms"]
            .as_i64()
            .is_some_and(|at| self.now >= at)
        {
            self.log.push(format!("{kind} expired"));
            return json!({"retcode": null, "error": "expired: not executed"});
        }
        if kind == "cancel" {
            return self.cancel(request["order"].as_u64().unwrap());
        }
        let volume: i128 = request["volume"].as_str().unwrap().parse().unwrap();
        let volume = i64::try_from(volume).unwrap_or(i64::MAX);
        let close = kind == "close";
        let signed = if close {
            if self.net == 0 || request["position"] != self.position {
                self.log.push("close of nothing".to_owned());
                return json!({"retcode": null, "error": "position is not open: nothing to close"});
            }
            -self.net.signum() * volume.min(self.net.abs())
        } else if request["side"] == "buy" {
            volume
        } else {
            -volume
        };
        match self.answers.pop_front().unwrap_or(Answer::Accept) {
            Answer::Accept => {
                self.log.push(format!("{kind} {signed}"));
                let order = request["kind"].as_str().unwrap_or("market").to_owned();
                Self::done(self.enqueue(signed, close, order))
            }
            Answer::Refuse => {
                self.log.push(format!("{kind} {signed} refused"));
                json!({"retcode": 10006, "comment": "Request rejected", "order": 0})
            }
            Answer::Unread => json!({
                "retcode": null, "code": "account.unread", "error": "not executed: the account could not be read",
                "logged_in": null,
            }),
            Answer::Timeout(goes_out) => {
                self.log
                    .push(format!("{kind} {signed} timeout {goes_out:?}"));
                self.excused = true;
                if let Some(after) = goes_out {
                    self.late.push((self.now + after, signed, close));
                }
                json!({"retcode": 10012, "comment": "Request timed out", "order": 0})
            }
        }
    }

    fn enqueue(&mut self, left: i64, close: bool, kind: String) -> u64 {
        let ticket = self.ticket();
        self.queue.push(Queued {
            ticket,
            left,
            kind,
            close,
        });
        ticket
    }

    fn cancel(&mut self, ticket: u64) -> Value {
        let at = self.queue.iter().position(|order| order.ticket == ticket);
        self.log.push(format!("cancel {}", at.is_some()));
        let Some(at) = at else {
            return json!({"retcode": 10013, "comment": "Invalid request", "order": 0});
        };
        self.queue.remove(at);
        self.closed.push((ticket, "canceled"));
        Self::done(ticket)
    }

    /// The bridge's session is over: what it had not read is gone, what it
    /// had not said is not said. A new process forgets its answers too.
    pub fn new_session(&mut self, same_process: bool) {
        self.inbox.clear();
        self.closed.clear();
        self.deals_sent = 0;
        self.watching = None;
        self.mute = false;
        if !same_process {
            self.cache.clear();
        }
    }

    // --- the exchange -------------------------------------------------------

    /// Fill up to `most` of one order.
    pub fn fill(&mut self, at: usize, most: i64) {
        let Queued {
            ticket,
            left,
            close,
            ..
        } = self.queue[at].clone();
        let part = left.signum() * left.abs().min(most);
        self.deal(ticket, part, "expert", close);
        self.queue[at].left -= part;
        if self.queue[at].left == 0 {
            self.queue.remove(at);
            self.closed.push((ticket, "filled"));
        }
    }

    pub fn fill_all(&mut self) {
        while !self.queue.is_empty() {
            self.fill(0, i64::MAX);
        }
    }

    fn deal(&mut self, order: u64, signed: i64, reason: &str, close: bool) {
        let before = self.net;
        self.net += signed;
        let size = Decimal::from(signed.abs());
        let price = Decimal::from(self.price);
        if before == 0 || before.signum() == signed.signum() {
            let held = Decimal::from(before.abs());
            self.average = (self.average * held + price * size) / (held + size);
        } else {
            let closed = Decimal::from(before.abs().min(signed.abs()));
            let side = Decimal::from(before.signum());
            self.realised += (price - self.average) * side * closed;
            if signed.abs() > before.abs() {
                self.average = price;
            }
        }
        let turned = self.net != 0 && before != 0 && self.net.signum() != before.signum();
        let entry = if before == 0 || before.signum() == signed.signum() {
            "in"
        } else if turned {
            "inout"
        } else {
            "out"
        };
        if close && !self.excused && entry != "out" {
            self.crossed
                .push(format!("a close took {before} to {}", self.net));
        }
        if before == 0 || turned {
            self.position = order;
        }
        self.log.push(format!(
            "[{reason} {signed}: {before} to {} at {}]",
            self.net, self.price
        ));
        let deal = self.ticket();
        self.deals.push(json!({
            "ticket": deal, "order": order, "position_id": self.position,
            "side": if signed > 0 { "buy" } else { "sell" }, "entry": entry,
            "reason": reason, "volume": signed.abs().to_string(),
            "price": self.price.to_string(), "magic": MAGIC, "time_msc": 0,
        }));
    }

    /// The protective stop at the broker takes the whole position off.
    pub fn stop(&mut self) {
        if self.net != 0 {
            self.excused = true;
            let ticket = self.ticket();
            self.deal(ticket, -self.net, "sl", false);
        }
    }

    /// The exchange drops what is left of one order.
    pub fn drop_rest(&mut self, at: usize) {
        let order = self.queue.remove(at);
        self.log.push(format!("dropped {}", order.left));
        self.closed.push((order.ticket, "canceled"));
    }

    // --- the state ----------------------------------------------------------

    /// The state as the bridge sends it.
    pub fn state(&mut self) {
        let due: Vec<_> = (self.late.iter())
            .filter(|(at, ..)| *at <= self.now)
            .copied()
            .collect();
        self.late.retain(|(at, ..)| *at > self.now);
        for (_, signed, close) in due {
            self.log.push(format!("late {signed}"));
            self.enqueue(signed, close, "market".to_owned());
        }
        let orders = self.queue.clone();
        self.push_state((self.net, self.position, self.average), &orders);
    }

    /// A fill in the middle of one read: the position is from before it, the
    /// deals from after, and the order list from either side.
    pub fn torn_state(&mut self, at: usize, most: i64, orders_from_before: bool) {
        let position = (self.net, self.position, self.average);
        let before = self.queue.clone();
        self.fill(at, most);
        let orders = if orders_from_before {
            before
        } else {
            self.queue.clone()
        };
        self.push_state(position, &orders);
    }

    fn push_state(&mut self, (net, position, average): (i64, u64, Decimal), orders: &[Queued]) {
        let Some(symbol) = self.watching.clone().filter(|_| !self.mute) else {
            return;
        };
        if symbol == "-" {
            return;
        }
        if self.logged_out {
            self.bridge.push(&json!({
                "type": "state", "symbol": symbol, "account": null, "halted": self.halted,
                "positions": [], "orders": [], "deals": [], "closed_orders": [],
            }));
            return;
        }
        let elsewhere = |symbol: &str, net: i64| {
            let own = json!({
                "symbol": symbol, "net_volume": net.to_string(), "positions": 1, "orders": 0,
            });
            if net == 0 { vec![] } else { vec![own] }
        };
        let account = json!({
            "login": if self.other_login { 7 } else { 1_234_567 },
            "server": "Broker-1", "company": "Broker Ltd",
            "trade_mode": self.trade_mode, "margin_mode": "exchange",
            "balance": "100000.00", "currency": "BRL",
        });
        if symbol != SYMBOL || self.other_login {
            let away = symbol != SYMBOL && !self.other_login;
            let held = if away && self.other_net != 0 {
                vec![json!({
                    "ticket": 88, "side": if self.other_net > 0 { "buy" } else { "sell" },
                    "volume": self.other_net.abs().to_string(), "price_open": "5000",
                    "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
                })]
            } else if self.other_login && symbol == SYMBOL && self.theirs != 0 {
                vec![json!({
                    "ticket": 55, "side": "buy",
                    "volume": if self.garbled { "two".to_owned() } else { self.theirs.to_string() },
                    "price_open": "10000", "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
                })]
            } else {
                vec![]
            };
            let own = if away {
                elsewhere(SYMBOL, self.net)
            } else {
                vec![]
            };
            self.bridge.push(&json!({
                "type": "state", "symbol": symbol, "halted": self.halted, "account": account,
                "positions": held, "orders": [], "deals": [], "closed_orders": [],
                "own_elsewhere": own,
            }));
            return;
        }
        let positions = if net == 0 || self.hidden {
            Vec::new()
        } else {
            vec![json!({
                "ticket": position, "side": if net > 0 { "buy" } else { "sell" },
                "volume": if self.garbled { "two".to_owned() } else { net.abs().to_string() },
                "price_open": average.to_string(),
                "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
            })]
        };
        let listed: Vec<Value> = (orders.iter())
            .map(|order| {
                json!({
                    "ticket": order.ticket,
                    "side": if order.left > 0 { "buy" } else { "sell" },
                    "kind": order.kind.as_str(), "volume": order.left.abs().to_string(),
                    "price": self.price.to_string(), "sl": null, "tp": null,
                    "magic": MAGIC, "time_setup_msc": 0,
                })
            })
            .collect();
        // One still in the list this state carries is reported in the next.
        let (later, ended): (Vec<_>, Vec<_>) = std::mem::take(&mut self.closed)
            .into_iter()
            .partition(|(ticket, _)| orders.iter().any(|order| order.ticket == *ticket));
        self.closed = later;
        let ended: Vec<Value> = (ended.iter())
            .map(|(ticket, state)| json!({"ticket": ticket, "state": state}))
            .collect();
        let deals = if self.withhold {
            Vec::new()
        } else {
            self.deals[self.deals_sent..].to_vec()
        };
        if !self.withhold {
            self.deals_sent = self.deals.len();
        }
        self.bridge.push(&json!({
            "type": "state", "symbol": SYMBOL, "halted": self.halted,
            "account": account,
            "positions": positions, "orders": listed, "deals": deals,
            "closed_orders": ended, "own_elsewhere": elsewhere(OTHER, self.other_net),
        }));
    }
}
