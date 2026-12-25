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
    /// 10012: nobody knows. It goes out this many milliseconds later, or never.
    Timeout(Option<i64>),
    /// 10031: the trade server was lost. As above.
    ServerLost(Option<i64>),
    /// `order_send` returned nothing. As above.
    Nothing(Option<i64>),
    /// Taken, without saying under which ticket.
    NoTicket,
    /// Any other return code; it goes out as after a timeout.
    Code(i64, Option<i64>),
    /// `order_send` returned nothing, with this `last_error`.
    LastError(i64, Option<i64>),
    /// It is at the exchange, and the code is unclear: with its ticket or not.
    Out(i64, bool),
}

/// What the broker keeps of the comment on an order and its deals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comments {
    Kept,
    Dropped,
    Cut(usize),
    /// Its own words in place of ours.
    Other,
    /// An older bridge: the lines have no such field.
    NoField,
}

#[derive(Debug, Clone)]
pub struct Queued {
    pub ticket: u64,
    /// Bought positive, sold negative: what is not filled yet.
    pub left: i64,
    pub kind: String,
    pub close: bool,
    /// The id of the request it came from.
    pub tag: String,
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
    /// It is logged in all the same: only its lists failed, and that is said.
    pub lists_fail: bool,
    /// What the own position line holds in place of a good field.
    pub garbled: Option<(&'static str, Value)>,
    /// Another login, flat and without history, is in.
    pub other_login: bool,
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
    /// What the broker answers to every cancel, in place of doing it.
    pub cancel_code: Option<i64>,
    pub halted: bool,
    /// The bridge keeps a halt to the accounts it names.
    pub by_account: bool,
    /// A bridge that reads the account in a request and knows every close.
    pub names: bool,
    halted_on: Vec<Value>,
    processes: u32,
    /// The kill switch's own closes, and when it sweeps next.
    swept: Vec<u64>,
    sweeps_at: i64,
    watching: Option<String>,
    tickets: u64,
    /// Sent and not read by the bridge yet.
    inbox: VecDeque<Value>,
    late: Vec<(i64, i64, bool, String)>,
    /// The request being executed.
    tag: String,
    pub comments: Comments,
    /// Answers wait in the bridge while it goes on saying its state.
    pub hold_replies: bool,
    held: Vec<Value>,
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
            lists_fail: false,
            garbled: None,
            other_login: false,
            withhold: false,
            other_net: 0,
            average: Decimal::from(10_000),
            realised: Decimal::ZERO,
            log: Vec::new(),
            crossed: Vec::new(),
            excused: false,
            cancel_code: None,
            halted: false,
            by_account: false,
            names: true,
            halted_on: Vec::new(),
            processes: 1,
            swept: Vec::new(),
            sweeps_at: 0,
            watching: None,
            tickets: 900,
            inbox: VecDeque::new(),
            late: Vec::new(),
            tag: String::new(),
            comments: Comments::NoField,
            hold_replies: false,
            held: Vec::new(),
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
        self.tag.clone_from(&id);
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
        if self.hold_replies {
            self.held.push(line);
        } else if !self.mute {
            self.bridge.push(&line);
        }
    }

    pub fn release_replies(&mut self) {
        self.hold_replies = false;
        for line in std::mem::take(&mut self.held) {
            self.bridge.push(&line);
        }
    }

    fn comment(&self, tag: &str) -> Value {
        match self.comments {
            Comments::Kept => json!(tag),
            Comments::Dropped => json!(""),
            Comments::Cut(most) => json!(tag.chars().take(most).collect::<String>()),
            Comments::Other => json!("q-broker 17"),
            Comments::NoField => Value::Null,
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
        let meant = request.get("account").filter(|_| self.names)?;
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
                self.halted_on = request["accounts"].as_array().cloned().unwrap_or_default();
                self.sweeps_at = 0;
                return json!({"retcode": null, "durable": true, "halted": true});
            }
            "resume" => {
                self.halted = false;
                self.swept.clear();
                return json!({"retcode": null, "halted": false});
            }
            "submit" | "close" | "cancel" => {}
            _ => return Self::done(0),
        }
        if let Some(refused) = self.over_account(&kind, request) {
            return refused;
        }
        if self.other_login {
            self.log.push(format!("{kind} on another login"));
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
        if kind == "submit" && self.halted {
            self.log.push("submit while halted".to_owned());
            return json!({"retcode": null, "code": "kill.halted", "error": "halted: no new entries"});
        }
        if kind == "cancel" {
            return self.cancel(request["order"].as_u64().unwrap());
        }
        let sweeps = |order: &Queued| self.swept.contains(&order.ticket);
        if kind == "close" && self.names && self.halted && self.queue.iter().any(sweeps) {
            self.log.push("close beside the sweep refused".to_owned());
            return json!({"retcode": null, "code": "kill.halted", "error": "kill.halted: not executed"});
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
            Answer::NoTicket => {
                self.log.push(format!("{kind} {signed} without a ticket"));
                let order = request["kind"].as_str().unwrap_or("market").to_owned();
                self.enqueue(signed, close, order);
                Self::done(0)
            }
            Answer::Code(code, goes_out) => {
                self.unsure(&kind, signed, close, goes_out);
                json!({"retcode": code, "comment": "Unclear", "order": 0})
            }
            Answer::LastError(code, goes_out) => {
                self.unsure(&kind, signed, close, goes_out);
                json!({"retcode": null, "error": format!("order_send returned nothing ({code}): x")})
            }
            Answer::Out(code, ticketed) => {
                self.log.push(format!("{kind} {signed} out with {code}"));
                let order = request["kind"].as_str().unwrap_or("market").to_owned();
                let ticket = self.enqueue(signed, close, order);
                json!({"retcode": code, "comment": "Unclear", "order": if ticketed { ticket } else { 0 }})
            }
            Answer::Timeout(goes_out) => {
                self.unsure(&kind, signed, close, goes_out);
                json!({"retcode": 10012, "comment": "Request timed out", "order": 0})
            }
            Answer::ServerLost(goes_out) => {
                self.unsure(&kind, signed, close, goes_out);
                json!({"retcode": 10031, "comment": "No connection", "order": 0})
            }
            Answer::Nothing(goes_out) => {
                self.unsure(&kind, signed, close, goes_out);
                json!({"retcode": null, "error": "order_send returned nothing (-10005): timeout"})
            }
        }
    }

    fn unsure(&mut self, kind: &str, signed: i64, close: bool, goes_out: Option<i64>) {
        self.log
            .push(format!("{kind} {signed} unsure {goes_out:?}"));
        if let Some(after) = goes_out {
            self.late
                .push((self.now + after, signed, close, self.tag.clone()));
        }
    }

    /// A close is at the exchange or may still get there.
    pub fn close_pending(&self) -> bool {
        self.queue.iter().any(|order| order.close) || self.late.iter().any(|late| late.2)
    }

    /// The kill switch's sweep, once a second while it is latched: cancel
    /// every order but its own closes, and once none is left close.
    fn sweep(&mut self) {
        if !self.halted || self.now < self.sweeps_at || self.logged_out || self.other_login {
            return;
        }
        let here = json!({"login": 1_234_567, "server": "Broker-1"});
        if self.by_account && !self.halted_on.contains(&here) {
            return;
        }
        self.sweeps_at = self.now + 1_000;
        let theirs: Vec<u64> = (self.queue.iter())
            .filter(|order| !(self.names && order.close))
            .map(|order| order.ticket)
            .filter(|ticket| !self.swept.contains(ticket))
            .collect();
        for ticket in &theirs {
            self.cancel(*ticket);
        }
        let closing = (self.queue.iter())
            .any(|order| self.swept.contains(&order.ticket) || (self.names && order.close));
        let closing = closing || (self.names && self.late.iter().any(|late| late.2));
        if theirs.is_empty() && !closing && self.net != 0 {
            self.log.push(format!("sweep {}", -self.net));
            self.tag = "quantick kill switch".to_owned();
            let ticket = self.enqueue(-self.net, true, "market".to_owned());
            self.swept.push(ticket);
        }
    }

    /// An own order nobody here sent rests at the broker.
    pub fn stray(&mut self, left: i64) {
        self.tag = "stray".to_owned();
        self.enqueue(left, false, "limit".to_owned());
    }

    fn enqueue(&mut self, left: i64, close: bool, kind: String) -> u64 {
        let ticket = self.ticket();
        self.queue.push(Queued {
            ticket,
            left,
            kind,
            close,
            tag: self.tag.clone(),
        });
        ticket
    }

    fn cancel(&mut self, ticket: u64) -> Value {
        if let Some(code) = self.cancel_code {
            self.log.push(format!("cancel answered {code}"));
            return json!({"retcode": code, "comment": "Not cancelled", "order": 0});
        }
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
    pub fn new_session(&mut self, same_process: bool) -> String {
        self.inbox.clear();
        self.closed.clear();
        self.held.clear();
        self.hold_replies = false;
        self.deals_sent = 0;
        self.watching = None;
        self.mute = false;
        if !same_process {
            self.cache.clear();
            self.processes += 1;
        }
        format!("bridge-{}", self.processes)
    }

    // --- the exchange -------------------------------------------------------

    /// Fill up to `most` of one order.
    pub fn fill(&mut self, at: usize, most: i64) {
        let Queued {
            ticket,
            left,
            close,
            tag,
            ..
        } = self.queue[at].clone();
        self.tag = tag;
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
            "comment": self.comment(&self.tag),
        }));
    }

    /// A trade made outside this app while it could not look.
    pub fn by_hand(&mut self, signed: i64) {
        if signed != 0 {
            self.excused = true;
            self.tag = "by hand".to_owned();
            let ticket = self.ticket();
            self.deal(ticket, signed, "client", false);
        }
    }

    /// The protective stop at the broker takes the whole position off.
    pub fn stop(&mut self) {
        if self.net != 0 {
            self.excused = true;
            self.tag = "[sl]".to_owned();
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
            .cloned()
            .collect();
        self.late.retain(|(at, ..)| *at > self.now);
        for (_, signed, close, tag) in due {
            self.tag = tag;
            self.log.push(format!("late {signed}"));
            self.enqueue(signed, close, "market".to_owned());
        }
        self.sweep();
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

    /// The same with the protective stop as the fill in the middle.
    pub fn torn_stop(&mut self) {
        let position = (self.net, self.position, self.average);
        self.stop();
        let orders = self.queue.clone();
        self.push_state(position, &orders);
    }

    /// Every read falls in the middle of a fill nobody here sent: of the
    /// protective stop, or of one that adds to the position.
    pub fn torn_part(&mut self, most: i64, adds: bool) {
        let position = (self.net, self.position, self.average);
        let part = self.net.signum() * self.net.abs().min(most);
        if part != 0 {
            self.tag = "[sl]".to_owned();
            let ticket = self.ticket();
            if adds {
                self.deal(ticket, part, "expert", false);
            } else {
                self.excused = true;
                self.deal(ticket, -part, "sl", false);
            }
        }
        let orders = self.queue.clone();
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
                "type": "state", "symbol": symbol, "account": null, "halted": self.halted, "halted_on": self.halted_on,
                "lists_unread": self.lists_fail,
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
            } else {
                vec![]
            };
            let own = if away {
                elsewhere(SYMBOL, self.net)
            } else {
                vec![]
            };
            self.bridge.push(&json!({
                "type": "state", "symbol": symbol, "halted": self.halted, "halted_on": self.halted_on, "account": account,
                "positions": held, "orders": [], "deals": [], "closed_orders": [],
                "own_elsewhere": own,
            }));
            return;
        }
        let mut positions = if net == 0 {
            Vec::new()
        } else {
            vec![json!({
                "ticket": position, "side": if net > 0 { "buy" } else { "sell" },
                "volume": net.abs().to_string(), "price_open": average.to_string(),
                "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
            })]
        };
        if let (Some(line), Some((field, value))) = (positions.first_mut(), &self.garbled) {
            line[*field] = value.clone();
        }
        let listed: Vec<Value> = (orders.iter())
            .map(|order| {
                json!({
                    "ticket": order.ticket,
                    "side": if order.left > 0 { "buy" } else { "sell" },
                    "kind": order.kind.as_str(), "volume": order.left.abs().to_string(),
                    "price": self.price.to_string(), "sl": null, "tp": null,
                    "magic": MAGIC, "time_setup_msc": 0, "comment": self.comment(&order.tag),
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
            "type": "state", "symbol": SYMBOL, "halted": self.halted, "halted_on": self.halted_on,
            "account": account,
            "positions": positions, "orders": listed, "deals": deals,
            "closed_orders": ended, "own_elsewhere": elsewhere(OTHER, self.other_net),
        }));
    }
}
