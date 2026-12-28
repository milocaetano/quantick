//! Throwaway: random sessions over the real MetaTrader venue, run on two trees.
#![allow(warnings, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{Hash, Hasher};

use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle};
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::ToastKind;
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockMode, LockRules, TradingLock};
use quantick_trading::{
    Bracket, BracketTarget, BrokerVenue, CloseAmount, OrderId, OrderIntent, TradeOrigin,
    TradingVenue, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

const SYMS: [&str; 2] = ["WINZ26", "WDOZ26"];
const MAGIC: u64 = 7_710_001;
const LOGINS: [u64; 2] = [1_234_567, 7];
const T0: i64 = 1_800_000_000_000;

#[derive(Clone)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> i64 {
        (self.next() % n) as i64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ans {
    Ok,
    Refuse,
    Nothing,
    NoTicket,
    Unread,
    Unsent,
    Timeout(Option<i64>),
}

#[derive(Clone, Debug)]
struct Ord_ {
    ticket: u64,
    sym: usize,
    left: i64,
    kind: String,
    close: bool,
    price: i64,
    name: String,
}

#[derive(Clone, Debug, Default)]
struct Acct {
    net: [i64; 2],
    pos: [u64; 2],
    avg: [i64; 2],
    sl: [Option<String>; 2],
    orders: Vec<Ord_>,
    late: Vec<(i64, Ord_)>,
    deals: [Vec<Value>; 2],
    closed: Vec<(usize, u64, &'static str)>,
}

#[derive(Clone, Debug)]
struct Meta {
    sym: usize,
    login: usize,
    flatten: bool,
    at: i64,
}

#[derive(Clone, Debug)]
struct Refused {
    id: String,
    why: String,
}

struct Ex {
    bridge: FakeBridgeHandle,
    connected: bool,
    mute: bool,
    now: i64,
    price: i64,
    accts: [Acct; 2],
    login: usize,
    out: bool,
    watching: Option<String>,
    deals_sent: usize,
    inbox: VecDeque<Value>,
    cache: BTreeMap<String, Value>,
    answers: VecDeque<Ans>,
    tickets: u64,
    hide_pos: bool,
    hide_orders: bool,
    withhold: bool,
    unread_pos: bool,
    names: bool,
    halted: bool,
    log: Vec<String>,
    refused: Vec<Refused>,
    told: BTreeSet<String>,
    metas: BTreeMap<String, Meta>,
    dropped: Vec<(u64, usize, usize, bool)>,
    stop_gone: [[bool; 2]; 2],
    /// A stop was among them.
    was_stop: [[bool; 2]; 2],
    /// Cancelled, and no list was sent since.
    untold: [[bool; 2]; 2],
    old_session: u64,
    /// A flatten asked to cancel an order there.
    asked: [[bool; 2]; 2],
}

fn buy(signed: i64) -> &'static str {
    if signed > 0 { "buy" } else { "sell" }
}

impl Ex {
    fn new(bridge: FakeBridgeHandle, names: bool) -> Self {
        Self {
            bridge,
            connected: false,
            mute: false,
            now: T0,
            price: 10_000,
            accts: [Acct::default(), Acct::default()],
            login: 0,
            out: false,
            watching: None,
            deals_sent: 0,
            inbox: VecDeque::new(),
            cache: BTreeMap::new(),
            answers: VecDeque::new(),
            tickets: 900,
            hide_pos: false,
            hide_orders: false,
            withhold: false,
            unread_pos: false,
            names,
            halted: false,
            log: Vec::new(),
            refused: Vec::new(),
            told: BTreeSet::new(),
            metas: BTreeMap::new(),
            dropped: Vec::new(),
            stop_gone: [[false; 2]; 2],
            was_stop: [[false; 2]; 2],
            untold: [[false; 2]; 2],
            old_session: 0,
            asked: [[false; 2]; 2],
        }
    }
    fn ticket(&mut self) -> u64 {
        self.tickets += 1;
        self.tickets
    }
    fn accept(&mut self, most: usize) {
        for _ in 0..most {
            let Some(request) = self.inbox.pop_front() else { return };
            let id = request["id"].as_str().unwrap().to_owned();
            let mut line = if let Some(known) = self.cache.get(&id) {
                known.clone()
            } else if request["replay_only"] == true {
                json!({"retcode": null, "unknown": true, "error": "never received: not executed"})
            } else {
                self.execute(&request)
            };
            line["type"] = json!("reply");
            line["id"] = json!(id.clone());
            self.cache.insert(id.clone(), line.clone());
            if self.mute {
                continue;
            }
            self.bridge.push(&line);
            if request["type"] == "close" && self.told.insert(id.clone()) {
                let why = match (&line["error"], line["retcode"].as_i64()) {
                    (Value::String(error), _) => Some(error.clone()),
                    (_, Some(10006)) => Some("10006 rejected".to_owned()),
                    _ => None,
                };
                if let Some(why) = why {
                    let why = why.split([':', '(']).next().unwrap().trim().to_owned();
                    self.log.push(format!("bridge refuses close {id}: {why}"));
                    self.refused.push(Refused { id, why });
                }
            }
        }
    }
    fn execute(&mut self, r: &Value) -> Value {
        let kind = r["type"].as_str().unwrap().to_owned();
        match kind.as_str() {
            "watch" => {
                let watching = r["symbol"].as_str().map(str::to_owned);
                if watching != self.watching {
                    for acct in &mut self.accts {
                        acct.closed.clear();
                    }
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
            _ => {}
        }
        let unread = || json!({"retcode": null, "code": "account.unread", "error": "not executed: it is for 1 at B, and the account logged in cannot be read", "logged_in": null});
        if self.out {
            return unread();
        }
        if r["account"]["login"].as_u64() != Some(LOGINS[self.login]) {
            return json!({"retcode": null, "code": "account.other", "error": "not executed: it is for another account",
                "logged_in": {"login": LOGINS[self.login], "server": "Broker-1"}});
        }
        if kind == "submit" && self.halted {
            return json!({"retcode": null, "code": "kill.halted", "error": "kill.halted: the kill switch is latched; no new entries until it is resumed - not executed"});
        }
        let close = kind == "close";
        let mut target = None;
        if close {
            let ticket = r["position"].as_u64().unwrap();
            target = (0..2).find(|s| {
                let a = &self.accts[self.login];
                a.pos[*s] == ticket && a.net[*s] != 0 && !self.hide_pos
            });
            if target.is_none() {
                return json!({"retcode": null, "error": format!("position {ticket} is not open: nothing to close")});
            }
        }
        if r["expires_ms"].as_i64().is_some_and(|at| self.now >= at) {
            return json!({"retcode": null, "error": "expired 9 ms ago: quantick stopped waiting for it - not executed"});
        }
        let answer = self.answers.pop_front().unwrap_or(Ans::Ok);
        match answer {
            Ans::Refuse => return json!({"retcode": 10006, "comment": "Request rejected", "order": 0}),
            Ans::Unread => return unread(),
            Ans::Unsent => return json!({"retcode": null, "error": "order_send returned nothing (-8): auto-trading disabled"}),
            _ => {}
        }
        let done = |ticket: u64| {
            json!({"retcode": 10009, "comment": "done", "order": ticket, "deal": 0, "volume": "0", "price": "0"})
        };
        let id = r["id"].as_str().unwrap().to_owned();
        if kind == "cancel" || kind == "modify" {
            let ticket = r["order"].as_u64().unwrap();
            let acct = &mut self.accts[self.login];
            let Some(at) = acct.orders.iter().position(|o| o.ticket == ticket) else {
                return json!({"retcode": 10013, "comment": "Invalid request", "order": 0});
            };
            if kind == "modify" {
                acct.orders[at].price = r["price"].as_str().unwrap().parse().unwrap_or(10_000);
                return done(ticket);
            }
            let gone = acct.orders.remove(at);
            acct.closed.push((gone.sym, ticket, "canceled"));
            if self.metas.get(&id).is_some_and(|m| m.flatten) {
                self.stop_gone[self.login][gone.sym] = true;
                self.untold[self.login][gone.sym] = true;
                self.was_stop[self.login][gone.sym] |= gone.kind == "stop";
            }
            self.log.push(format!("cancelled {ticket}"));
            return done(ticket);
        }
        if kind == "sltp" {
            let ticket = r["position"].as_u64().unwrap();
            let acct = &mut self.accts[self.login];
            for s in 0..2 {
                if acct.pos[s] == ticket {
                    acct.sl[s] = r["sl"].as_str().map(str::to_owned);
                }
            }
            return done(0);
        }
        if !close && answer == Ans::Nothing {
            return json!({"retcode": 10006, "comment": "Request rejected", "order": 0});
        }
        if answer == Ans::Nothing {
            return json!({"retcode": null, "error": "position is not open: nothing to close"});
        }
        let volume: i64 = r["volume"].as_str().unwrap().parse().unwrap_or(1);
        let sym = target.unwrap_or_else(|| usize::from(r["symbol"] == SYMS[1]));
        let left = if close {
            let net = self.accts[self.login].net[sym];
            -net.signum() * volume.min(net.abs())
        } else if r["side"] == "buy" {
            volume
        } else {
            -volume
        };
        let order = Ord_ {
            ticket: self.ticket(),
            sym,
            left,
            kind: r["kind"].as_str().unwrap_or("market").to_owned(),
            close,
            price: r["price"].as_str().and_then(|p| p.parse().ok()).unwrap_or(self.price),
            name: id,
        };
        let ticket = order.ticket;
        self.log.push(format!("bridge {answer:?} {kind} {left} {} ticket {ticket}", SYMS[sym]));
        let acct = &mut self.accts[self.login];
        match answer {
            Ans::Timeout(after) => {
                if let Some(after) = after {
                    acct.late.push((self.now + after, order));
                }
                json!({"retcode": 10012, "comment": "Request timed out", "order": 0})
            }
            Ans::NoTicket => {
                acct.orders.push(order);
                done(0)
            }
            _ => {
                acct.orders.push(order);
                done(ticket)
            }
        }
    }
    fn deal(&mut self, login: usize, sym: usize, order: u64, signed: i64, reason: &str, name: Option<String>) {
        let ticket = self.ticket();
        let price = self.price;
        let names = self.names;
        let acct = &mut self.accts[login];
        let before = acct.net[sym];
        let after = before + signed;
        acct.net[sym] = after;
        let turned = before != 0 && after != 0 && before.signum() != after.signum();
        let entry = if before == 0 || before.signum() == signed.signum() {
            "in"
        } else if turned {
            "inout"
        } else {
            "out"
        };
        if before == 0 || turned {
            acct.pos[sym] = order;
            acct.avg[sym] = price;
            acct.sl[sym] = None;
        }
        acct.deals[sym].push(json!({
            "ticket": ticket, "order": order, "position_id": acct.pos[sym], "side": buy(signed), "entry": entry,
            "reason": reason, "volume": signed.abs().to_string(), "price": price.to_string(), "magic": MAGIC,
            "time_msc": 0, "comment": name.filter(|_| names),
        }));
        if after == 0 {
            self.dropped.retain(|(_, s, l, _)| (*s, *l) != (sym, login));
        }
        self.log.push(format!("fill {signed} {}: {before} to {after}", SYMS[sym]));
    }
    fn fill(&mut self, at: usize, most: i64) {
        let login = self.login;
        let order = self.accts[login].orders[at].clone();
        let part = order.left.signum() * order.left.abs().min(most.max(1));
        self.deal(login, order.sym, order.ticket, part, "expert", Some(order.name.clone()));
        let acct = &mut self.accts[login];
        acct.orders[at].left -= part;
        if acct.orders[at].left == 0 {
            acct.orders.remove(at);
            acct.closed.push((order.sym, order.ticket, "filled"));
        }
    }
    fn drop_order(&mut self, at: usize) {
        let login = self.login;
        let order = self.accts[login].orders.remove(at);
        self.accts[login].closed.push((order.sym, order.ticket, "canceled"));
        self.log.push(format!("broker drops {} (close {})", order.ticket, order.close));
        if order.close && self.connected && order.ticket > self.old_session {
            self.dropped.push((order.ticket, order.sym, login, false));
        }
    }
    fn state(&mut self, torn: Option<(usize, i64)>) {
        if self.halted && !self.out {
            for sym in 0..2 {
                let login = self.login;
                let net = self.accts[login].net[sym];
                let busy = self.accts[login].orders.iter().any(|o| o.sym == sym && (o.close || o.name == "sweep"));
                let resting: Vec<u64> = self.accts[login].orders.iter().filter(|o| o.sym == sym && o.kind != "market").map(|o| o.ticket).collect();
                self.accts[login].orders.retain(|o| !resting.contains(&o.ticket));
                for t in resting {
                    self.accts[login].closed.push((sym, t, "canceled"));
                }
                if net != 0 && !busy {
                    let ticket = self.ticket();
                    let price = self.price;
                    self.accts[login].orders.push(Ord_ { ticket, sym, left: -net, kind: "market".into(), close: false, price, name: "sweep".into() });
                }
            }
        }
        let now = self.now;
        for acct in &mut self.accts {
            let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut acct.late).into_iter().partition(|(at, _)| *at <= now);
            acct.late = rest;
            acct.orders.extend(due.into_iter().map(|(_, o)| o));
        }
        let Some(symbol) = self.watching.clone().filter(|_| self.connected && !self.mute) else { return };
        let Some(sym) = SYMS.iter().position(|s| *s == symbol) else { return };
        if self.out {
            self.bridge.push(&json!({"type": "state", "symbol": symbol, "account": null, "halted": self.halted,
                "positions": [], "orders": [], "deals": [], "closed_orders": []}));
            return;
        }
        let login = self.login;
        self.untold[login][sym] = false;
        let before = self.accts[login].clone();
        if let Some((at, most)) = torn.filter(|(at, _)| *at < before.orders.len()) {
            self.fill(at, most);
        }
        let magic = MAGIC;
        let positions = if before.net[sym] == 0 || self.hide_pos {
            vec![]
        } else {
            vec![json!({"ticket": before.pos[sym], "side": buy(before.net[sym]), "volume": before.net[sym].abs().to_string(),
                "price_open": if self.unread_pos { Value::Null } else { json!(before.avg[sym].to_string()) },
                "sl": before.sl[sym], "tp": null, "magic": magic, "time_msc": 0})]
        };
        let listed: Vec<&Ord_> = before.orders.iter().filter(|o| o.sym == sym && !self.hide_orders).collect();
        let tickets: BTreeSet<u64> = listed.iter().map(|o| o.ticket).collect();
        let orders: Vec<Value> = listed.iter().map(|o| json!({
            "ticket": o.ticket, "side": buy(o.left), "kind": o.kind, "volume": o.left.abs().to_string(),
            "price": o.price.to_string(), "sl": null, "tp": null, "magic": magic, "time_setup_msc": 0,
            "comment": Some(o.name.clone()).filter(|_| self.names),
        })).collect();
        let acct = &mut self.accts[login];
        let (ended, later): (Vec<_>, Vec<_>) = std::mem::take(&mut acct.closed).into_iter()
            .partition(|(s, t, _)| *s == sym && !tickets.contains(t));
        acct.closed = later;
        for (_, t, state) in &ended {
            if *state == "canceled" {
                for d in &mut self.dropped {
                    if d.0 == *t { d.3 = true; }
                }
            }
        }
        let ended: Vec<Value> = ended.iter().map(|(_, t, s)| json!({"ticket": t, "state": s})).collect();
        let acct = &self.accts[login];
        let deals = if self.withhold { vec![] } else { acct.deals[sym].get(self.deals_sent..).unwrap_or(&[]).to_vec() };
        if !self.withhold {
            self.deals_sent = acct.deals[sym].len();
        }
        let other = 1 - sym;
        let count = acct.orders.iter().filter(|o| o.sym == other).count();
        let elsewhere = if acct.net[other] == 0 && count == 0 { vec![] } else {
            vec![json!({"symbol": SYMS[other], "net_volume": acct.net[other].to_string(), "positions": u32::from(acct.net[other] != 0), "orders": count})]
        };
        self.bridge.push(&json!({
            "type": "state", "symbol": symbol, "halted": self.halted,
            "account": {"login": LOGINS[login], "server": "Broker-1", "company": "Broker Ltd", "trade_mode": "demo",
                "margin_mode": "exchange", "balance": "100000.00", "currency": "BRL"},
            "positions": positions, "orders": orders, "deals": deals, "closed_orders": ended, "own_elsewhere": elsewhere,
        }));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Op(u8, i64, i64);

const PUMP: u8 = 0;
const ACCEPT: u8 = 1;
const STATE: u8 = 2;
const TICK: u8 = 3;
const MARKET: u8 = 4;
const REST: u8 = 5;
const CLOSE: u8 = 6;
const PART: u8 = 7;
const FLATTEN: u8 = 8;
const HANDFLAT: u8 = 9;
const HANDCLOSE: u8 = 10;
const REVERSE: u8 = 11;
const CANCEL: u8 = 12;
const AMEND: u8 = 13;
const FILL: u8 = 14;
const DROP: u8 = 15;
const CUT: u8 = 16;
const CONNECT: u8 = 17;
const SYMBOL: u8 = 18;
const LOGIN: u8 = 19;
const OUT: u8 = 20;
const HIDEPOS: u8 = 21;
const HIDEORD: u8 = 22;
const WITHHOLD: u8 = 23;
const ANSWER: u8 = 24;
const HALT: u8 = 25;
const RESTART: u8 = 26;
const ACK: u8 = 27;
const DOUBTS: u8 = 28;
const SLTP: u8 = 29;
const TORN: u8 = 30;
const SLHIT: u8 = 31;
const UNREADPOS: u8 = 32;
const PRICE: u8 = 33;
const NAMES: [&str; 34] = ["pump", "accept", "state", "tick", "market", "rest", "close", "part", "flatten", "hand-flatten",
    "hand-close", "reverse", "cancel", "amend", "fill", "drop", "cut", "connect", "symbol", "login", "logout", "hide-pos",
    "hide-orders", "withhold", "answer", "halt", "restart", "ack", "ack-doubts", "sltp", "torn", "sl-hit", "unread-pos", "price"];

fn ops(seed: u64) -> Vec<Op> {
    let hides = std::env::var("ACCOUNT").as_deref() == Ok("1") && seed % 3 == 0;
    let mut r = Rng(seed);
    let calm = r.below(3) == 0;
    let n = if hides { 30 + r.below(60) } else { 8 + r.below(34) };
    let table: &[(u8, u64)] = if hides {
        &[(PUMP, 40), (MARKET, 10), (REST, 14), (CLOSE, 3), (FLATTEN, 2), (HANDFLAT, 2), (FILL, 12), (HIDEPOS, 9), (WITHHOLD, 5), (SLHIT, 2),
            (ANSWER, 3), (PRICE, 6), (CANCEL, 1), (TORN, 2), (CUT, 1), (CONNECT, 1), (DROP, 1)]
    } else if calm {
        &[(PUMP, 22), (ACCEPT, 8), (STATE, 6), (TICK, 3), (MARKET, 7), (REST, 7), (CLOSE, 6), (PART, 4), (FLATTEN, 7), (HANDFLAT, 7),
            (HANDCLOSE, 5), (REVERSE, 1), (CANCEL, 1), (AMEND, 1), (FILL, 8), (DROP, 4), (ANSWER, 14), (ACK, 2), (TORN, 1), (PRICE, 4)]
    } else {
        &[(PUMP, 18), (ACCEPT, 7), (STATE, 6), (TICK, 6), (MARKET, 6), (REST, 6), (CLOSE, 5), (PART, 3), (FLATTEN, 6), (HANDFLAT, 6),
            (HANDCLOSE, 5), (REVERSE, 2), (CANCEL, 2), (AMEND, 1), (FILL, 8), (DROP, 4), (CUT, 2), (CONNECT, 3), (SYMBOL, 3), (LOGIN, 1),
            (OUT, 2), (HIDEPOS, 3), (HIDEORD, 1), (WITHHOLD, 2), (ANSWER, 12), (HALT, 1), (RESTART, 1), (ACK, 2), (DOUBTS, 2), (SLTP, 1),
            (TORN, 2), (SLHIT, 1), (UNREADPOS, 1), (PRICE, 4)]
    };
    let total: u64 = table.iter().map(|(_, w)| w).sum();
    (0..n).map(|_| {
        let mut at = r.next() % total;
        let kind = table.iter().find(|(_, w)| if at < *w { true } else { at -= w; false }).unwrap().0;
        Op(kind, r.below(12), r.below(12))
    }).collect()
}

enum Sut {
    Venue(Box<Mt5Venue>),
    Account(Box<PaperAccount>, Option<LockHandle>),
}

#[derive(Default)]
struct Out {
    sent: Vec<String>,
    words: Vec<String>,
    bad: Vec<(String, usize)>,
    info: BTreeMap<String, u32>,
    refusals: u32,
    closes: u32,
    drops: u32,
    waits_dropped: u32,
    lines: u32,
}

struct World {
    sut: Sut,
    ex: Ex,
    out: Out,
    new: bool,
    sym: usize,
    step: usize,
    printed: u64,
    flat_exit: bool,
    waited: bool,
    warned: bool,
    sessions: u32,
    dir: Option<std::path::PathBuf>,
    closes_now: u32,
    by_id: bool,
}

fn venue(tag: u32, sym: usize) -> (Mt5Venue, FakeBridgeHandle) {
    let (link, bridge) = FakeBridge::new();
    let config = BrokerConfig { symbol: SYMS[sym].into(), magic: MAGIC, deviation_points: 10, session_tag: format!("s{tag}") };
    (Mt5Venue::new(config, Box::new(link)), bridge)
}

fn side(signed: i64) -> Side {
    if signed > 0 { Side::Buy } else { Side::Sell }
}

impl World {
    fn new(seed: u64, account: bool, new: bool) -> Self {
        let mut r = Rng(seed ^ 0xABCD);
        let (venue, bridge) = venue(1, 0);
        let mut ex = Ex::new(bridge, r.below(2) == 0);
        let net = [2, 2, 3, 1, -2, 0, 1, -1][r.below(8) as usize];
        ex.accts[0].net = [net, r.below(3)];
        ex.accts[0].pos = [77, 88];
        ex.accts[0].avg = [10_000, 10_000];
        ex.accts[1].net = [r.below(2), 0];
        ex.accts[1].pos = [66, 67];
        ex.accts[1].avg = [10_000, 10_000];
        if net != 0 && r.below(4) != 0 {
            ex.accts[0].orders.push(Ord_ { ticket: 501, sym: 0, left: -net, kind: "stop".into(), close: false,
                price: 10_000 - net.signum() * 50, name: "old".into() });
        }
        let mut dir = None;
        let sut = if account {
            let at = std::env::temp_dir().join(format!("close-line-{}-{seed}", std::process::id()));
            let mut account = PaperAccount::with_trades_dir(at.join("paper"));
            dir = Some(at);
            account.set_symbol(SYMS[0]);
            let kind = r.below(4);
            let lock = (kind != 0).then(|| {
                let mut rules = LockRules { mode: if kind == 3 { LockMode::Warn } else { LockMode::Refuse }, ..LockRules::default() };
                rules.daily_loss.enabled = true;
                rules.daily_loss.limit_points = Decimal::from(5);
                rules.daily_loss.contract_margin_points = Decimal::ONE;
                rules.auto_flatten.enabled = kind != 3;
                let lock = LockHandle::new(TradingLock::new(rules, None));
                lock.tell(T0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
                account.set_trading_lock(lock.clone());
                account.set_lock_asset("WIN");
                lock
            });
            account.seed(&trade(0, T0, 10_000));
            account.attach_broker(Box::new(venue));
            if kind == 2 {
                let _ = lock.as_ref().unwrap().lock_now(account.lock_at());
            }
            Sut::Account(Box::new(account), lock)
        } else {
            let mut venue = venue;
            venue.seed(&trade(0, T0, 10_000));
            Sut::Venue(Box::new(venue))
        };
        let mut world = Self { sut, ex, out: Out::default(), new, sym: 0, step: 0, printed: 0, flat_exit: false, waited: false,
            warned: false, sessions: 1, dir, closes_now: 0, by_id: false };
        world.connect("bridge-1");
        for _ in 0..3 {
            world.pump(100);
        }
        world
    }
    fn b(&self) -> &dyn BrokerVenue {
        match &self.sut {
            Sut::Venue(venue) => &**venue,
            Sut::Account(account, _) => account.broker().unwrap(),
        }
    }
    fn connect(&mut self, name: &str) {
        self.ex.mute = false;
        self.ex.connected = true;
        self.ex.watching = None;
        self.ex.deals_sent = 0;
        self.ex.bridge.connect(name);
        self.poll();
    }
    fn say(&mut self, line: String) {
        self.out.sent.push(line);
    }
    fn events(&mut self, events: &[VenueEvent]) {
        for e in events {
            self.out.sent.push(format!("    said {e:?}"));
        }
        if self.new {
            self.out.waits_dropped += events.iter().filter(|e| matches!(e, VenueEvent::Notice(VenueNotice::ExitDropped | VenueNotice::ExitCut { .. }))).count() as u32;
        }
    }
    /// Take what the venue sent; a flatten sent it, or an exit that a flatten left.
    fn collect(&mut self, flatten: bool) {
        for line in self.ex.bridge.take_sent() {
            self.out.sent.push(format!("  > {line}"));
            let id = line["id"].as_str().unwrap().to_owned();
            if line["replay_only"] != true {
                if line["type"] == "close" {
                    self.out.closes += 1;
                    self.closes_now += 1;
                }
                // At the account level the lock flattens by itself.
                if line["type"] == "cancel" && (flatten || matches!(self.sut, Sut::Account(..)) && !self.by_id) {
                    let l = usize::from(line["account"]["login"].as_u64() == Some(LOGINS[1]));
                    self.ex.asked[l][self.sym] = true;
                }
                self.ex.metas.insert(id, Meta { sym: self.sym, login: usize::from(line["account"]["login"].as_u64() == Some(LOGINS[1])), flatten, at: self.ex.now });
            }
            self.ex.inbox.push_back(line);
        }
        for line in std::mem::take(&mut self.ex.log) {
            self.out.sent.push(format!("  < {line}"));
        }
    }
    fn poll(&mut self) {
        let now = self.ex.now;
        match &mut self.sut {
            Sut::Venue(venue) => {
                let mut events = BrokerVenue::poll(&mut **venue);
                events.extend(BrokerVenue::tick(&mut **venue, now));
                self.events(&events);
            }
            Sut::Account(account, lock) => {
                if let Some(lock) = lock {
                    lock.tell(now, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
                }
                account.tell_broker_time(now);
                let notices = account.poll_broker(now);
                self.out.sent.extend(notices.iter().map(|n| format!("    notice {n:?}")));
                self.toast();
            }
        }
        self.warned = false;
        let flatten = self.flat_exit;
        self.collect(flatten);
        self.after_events();
    }
    fn toast(&mut self) {
        if let Sut::Account(account, _) = &mut self.sut {
            if let Some(words) = account.take_notice().map(|n| n.words) {
                account.toast_painted(ToastKind::PressAgain, &words);
                self.out.words.push(format!("{}: {words}", self.step));
            }
        }
    }
    fn after_events(&mut self) {
        let waits = self.b().exit_waits();
        if !waits {
            self.flat_exit = false;
        }
    }
    fn pump(&mut self, ms: i64) {
        self.ex.now += ms;
        self.ex.accept(usize::MAX);
        self.ex.state(None);
        self.poll();
    }
    /// Every line of an exit, by the account and symbol it names.
    fn line(&self) -> BTreeMap<String, String> {
        let report = self.b().reconcile();
        report.unacked().map(ToString::to_string).filter(|l| l.starts_with("last exit on"))
            .map(|l| (l.split(": ").next().unwrap().to_owned(), l)).collect()
    }
    fn shown(&self) -> i64 {
        self.b().position().map_or(0, |o| {
            let q: i64 = o.quantity.normalize().to_string().parse().unwrap_or(99);
            if o.side == Side::Buy { q } else { -q }
        })
    }
    fn press(&mut self, flatten: bool, act: impl FnOnce(&mut Self) -> Vec<VenueEvent>) {
        let waited = self.b().exit_waits();
        let events = act(self);
        self.events(&events);
        self.toast();
        if flatten && self.b().exit_waits() {
            self.flat_exit = true;
        }
        self.collect(flatten || (waited && self.flat_exit));
    }
    fn bad(&mut self, what: String) {
        self.out.sent.push(format!("  !! {what}"));
        let step = self.step;
        self.out.bad.push((what, step));
    }
    fn info(&mut self, what: &str) {
        *self.out.info.entry(what.to_owned()).or_default() += 1;
    }
    fn run(&mut self, op: Op) {
        self.step += 1;
        let Op(kind, a, b) = op;
        self.say(format!("{}. {} {a} {b}", self.step, NAMES[kind as usize]));
        let before = self.line();
        let waited = self.b().exit_waits();
        let was = (self.ex.login, self.sym);
        self.closes_now = 0;
        self.by_id = matches!(kind, CANCEL | AMEND);
        let rested = !self.b().working_orders().is_empty();
        let now = self.ex.now;
        let signed = if b % 2 == 0 { 1 } else { -1 } * (1 + a % 3);
        let mut pressed = false;
        let mut acked = false;
        let origin = TradeOrigin::Trader;
        match kind {
            PUMP => self.pump([100, 300, 900, 100, 300, 900, 100, 300, 900, 1500, 2000, 900][a as usize]),
            ACCEPT => {
                self.ex.now += 50;
                self.ex.accept(if a < 6 { 1 } else { 9 });
                self.poll();
            }
            STATE => {
                self.ex.now += 50;
                self.ex.state(None);
                self.poll();
            }
            TICK => {
                for _ in 0..=(a / 2) {
                    self.ex.now += 1000;
                    self.poll();
                }
            }
            MARKET | REST => {
                let at = Decimal::from(self.ex.price + if signed > 0 { 40 } else { -40 } * if b < 8 { 1 } else { -1 });
                let size = Decimal::from(signed.abs());
                let intent = if kind == MARKET {
                    OrderIntent::market(side(signed), size)
                } else if b < 8 {
                    OrderIntent::stop(side(signed), size, at)
                } else {
                    OrderIntent::limit(side(signed), size, at)
                };
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) => v.submit(intent),
                    Sut::Account(acct, _) => acct.try_place_intent(intent).unwrap_or_default(),
                });
            }
            CLOSE => {
                pressed = true;
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) => v.close(CloseAmount::All),
                    Sut::Account(acct, _) => acct.close_position(),
                });
            }
            PART => {
                pressed = true;
                let size = Decimal::from(1 + a % 2);
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) => v.close(CloseAmount::Partial(size)),
                    Sut::Account(acct, _) => acct.close_half(size),
                });
            }
            FLATTEN => {
                pressed = true;
                self.press(true, |w| match &mut w.sut {
                    Sut::Venue(v) => v.flatten(),
                    Sut::Account(acct, _) => acct.flatten(),
                });
            }
            HANDFLAT | HANDCLOSE | REVERSE => {
                pressed = kind != REVERSE;
                let beside = if b < 6 { self.b().unclear_closes() } else { vec![] };
                let net = self.shown();
                self.press(kind == HANDFLAT, |w| match &mut w.sut {
                    Sut::Venue(v) => match kind {
                        HANDFLAT => v.flatten_by_hand(&origin, &beside),
                        HANDCLOSE => {
                            let amount = if a < 8 { CloseAmount::All } else { CloseAmount::Partial(Decimal::ONE) };
                            v.close_by_hand(&origin, amount, &beside, "press again")
                        }
                        _ if net != 0 => {
                            let intent = OrderIntent::market(side(-net), Decimal::from(2 * net.abs()));
                            v.reverse_by_hand(intent, &beside, "press again")
                        }
                        _ => vec![],
                    },
                    Sut::Account(acct, _) => match kind {
                        HANDFLAT => acct.flatten_by_hand(),
                        HANDCLOSE => acct.close_position(),
                        _ => acct.try_reverse_position(Bracket::none()).unwrap_or_default(),
                    },
                });
            }
            CANCEL | AMEND => {
                let id = self.b().working_orders().get(a as usize % 3).map(|o| o.id);
                if let Some(id) = id {
                    let price = Decimal::from(10_000 + (b - 6) * 10);
                    self.press(false, |w| match (&mut w.sut, kind) {
                        (Sut::Venue(v), CANCEL) => v.cancel(id),
                        (Sut::Venue(v), _) => v.amend_price(id, price),
                        (Sut::Account(acct, _), CANCEL) => acct.cancel_order(id),
                        (Sut::Account(acct, _), _) => acct.amend_order_price(id, price),
                    });
                }
            }
            FILL => {
                let n = self.ex.accts[self.ex.login].orders.len();
                if n > 0 {
                    self.ex.fill(a as usize % n, if b < 8 { 99 } else { 1 });
                }
            }
            DROP => {
                let n = self.ex.accts[self.ex.login].orders.len();
                if n > 0 {
                    self.ex.drop_order((n - 1).min(a as usize % n + b as usize % 2));
                    self.out.drops += 1;
                }
            }
            CUT => {
                if self.ex.connected {
                    self.ex.mute = true;
                    if a < 5 {
                        self.ex.accept(usize::MAX);
                    }
                    self.ex.inbox.clear();
                    self.ex.connected = false;
                    self.ex.bridge.disconnect();
                    self.poll();
                }
            }
            CONNECT => {
                if !self.ex.connected {
                    let same = a < 8;
                    if !same {
                        self.ex.cache.clear();
                        self.sessions += 100;
                    }
                    for acct in &mut self.ex.accts {
                        acct.closed.clear();
                    }
                    let name = if same { format!("bridge-{}", self.sessions / 100) } else { format!("bridge-{}", self.sessions / 100) };
                    let name = if self.sessions < 100 { "bridge-1".to_owned() } else { name + "x" };
                    self.connect(&name);
                }
            }
            SYMBOL => {
                self.sym = 1 - self.sym;
                let symbol = SYMS[self.sym];
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) => BrokerVenue::set_symbol(&mut **v, symbol),
                    Sut::Account(acct, _) => {
                        acct.set_symbol(symbol);
                        acct.seed(&trade(1, now, 10_000));
                        vec![]
                    }
                });
                if let Sut::Venue(v) = &mut self.sut {
                    v.seed(&trade(1, now, 10_000));
                }
            }
            LOGIN => {
                self.ex.login = 1 - self.ex.login;
                self.ex.deals_sent = 0;
                self.ex.state(None);
                self.poll();
            }
            OUT => {
                self.ex.out = !self.ex.out;
                self.ex.state(None);
                self.poll();
            }
            HIDEPOS => self.ex.hide_pos = !self.ex.hide_pos,
            HIDEORD => self.ex.hide_orders = !self.ex.hide_orders,
            WITHHOLD => self.ex.withhold = !self.ex.withhold,
            UNREADPOS => self.ex.unread_pos = !self.ex.unread_pos,
            ANSWER => {
                let answer = [Ans::Refuse, Ans::Refuse, Ans::Refuse, Ans::Nothing, Ans::Nothing, Ans::Unread, Ans::Unsent, Ans::NoTicket,
                    Ans::Timeout(None), Ans::Timeout(Some(1500)), Ans::Refuse, Ans::Nothing][a as usize];
                for _ in 0..(b % 3) {
                    self.ex.answers.push_back(Ans::Ok);
                }
                self.ex.answers.push_back(answer);
            }
            HALT => {
                let halted = self.b().halted();
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) if halted => v.resume(),
                    Sut::Venue(v) => v.halt(),
                    Sut::Account(acct, _) => {
                        acct.halt_all();
                        vec![]
                    }
                });
            }
            RESTART => {
                if a < 6 {
                    self.sessions += 1;
                    let (mut v, bridge) = venue(self.sessions % 100, self.sym);
                    self.ex.bridge = bridge;
                    self.ex.inbox.clear();
                    self.ex.cache.clear();
                    self.ex.metas.clear();
                    self.ex.told.clear();
                    self.ex.dropped.clear();
                    self.ex.old_session = self.ex.tickets;
                    self.ex.stop_gone = [[false; 2]; 2];
                    self.ex.was_stop = [[false; 2]; 2];
                    self.ex.asked = [[false; 2]; 2];
                    self.ex.halted = false;
                    for acct in &mut self.ex.accts {
                        acct.closed.clear();
                    }
                    v.seed(&trade(1, now, self.ex.price));
                    match &mut self.sut {
                        Sut::Venue(old) => *old = Box::new(v),
                        Sut::Account(acct, _) => {
                            acct.detach_broker();
                            acct.attach_broker(Box::new(v));
                        }
                    }
                    self.connect("bridge-r");
                    self.pump(100);
                    acked = true;
                }
            }
            ACK | DOUBTS => {
                let revision = self.b().reconcile().revision;
                let answer = match &mut self.sut {
                    Sut::Venue(v) if kind == ACK => v.ack_reconcile(revision).is_ok(),
                    Sut::Venue(v) => v.ack_doubts(revision).is_ok(),
                    Sut::Account(acct, _) => acct.ack_reconcile(revision, now).is_ok(),
                };
                self.say(format!("    acked {answer}"));
                acked = answer && (kind == ACK || matches!(self.sut, Sut::Account(..)));
                if acked && !before.is_empty() {
                    if !self.line().is_empty() {
                        self.bad("V3 the line stays after an ack".into());
                    }
                }
            }
            SLTP => {
                let stop = Some(Decimal::from(self.ex.price - self.shown().signum() * 30));
                self.press(false, |w| match &mut w.sut {
                    Sut::Venue(v) => v.amend_bracket(BracketTarget::Position, Bracket::whole(stop, None)),
                    Sut::Account(acct, _) => acct.set_position_bracket(stop, None).unwrap_or_default(),
                });
            }
            TORN => {
                self.ex.now += 100;
                self.ex.accept(usize::MAX);
                self.ex.state(Some((a as usize % 2, if b < 6 { 99 } else { 1 })));
                self.poll();
            }
            SLHIT => {
                let (login, sym) = (self.ex.login, self.sym);
                let net = self.ex.accts[login].net[sym];
                if net != 0 {
                    let ticket = self.ex.ticket();
                    self.ex.deal(login, sym, ticket, -net, "sl", None);
                }
            }
            PRICE => {
                self.ex.price += (a - 6) * 3;
                self.printed += 1;
                let print = trade(10 + self.printed, now, self.ex.price);
                match &mut self.sut {
                    Sut::Venue(v) => {
                        let events = v.on_trade(&print);
                        self.events(&events);
                    }
                    Sut::Account(acct, _) => {
                        acct.on_trade(&print);
                        self.toast();
                    }
                }
                let flatten = self.flat_exit;
                self.collect(flatten);
            }
            _ => {}
        }
        if rested && (kind == FLATTEN || kind == HANDFLAT || self.b().exit_waits() && (self.flat_exit || matches!(self.sut, Sut::Account(..)))) {
            self.ex.asked[was.0][was.1] = true;
        }
        if self.new {
            self.judge(op, before, waited, pressed, acked, was);
        } else {
            self.ex.refused.clear();
        }
        self.after_events();
        let b = self.b();
        let facts = format!("  = block {:?} shown {} working {} flight {} waits {} closing {} unclear {}", b.entry_block(), self.shown(),
            b.working_orders().len(), b.in_flight(), b.exit_waits(), b.closes_in_flight(), b.unclear_closes().len());
        self.say(facts);
    }
    /// Whether the broker holds a stop against the position, or none is open.
    fn stop_rests(&self, login: usize, sym: usize) -> bool {
        let a = &self.ex.accts[login];
        a.net[sym] != 0 && (a.sl[sym].is_some() || a.orders.iter().any(|o| o.sym == sym && o.kind == "stop" && o.left.signum() != a.net[sym].signum()))
    }
    fn judge(&mut self, op: Op, before: BTreeMap<String, String>, waited: bool, pressed: bool, acked: bool, was: (usize, usize)) {
        let after = self.line();
        let venue_level = matches!(self.sut, Sut::Venue(_));
        let lvl = if venue_level { "" } else { "account level, " };
        let key = |l: usize, s: usize| format!("last exit on {}, account {}", SYMS[s], LOGINS[l]);
        let no_words = |l: &str| !l.contains("no stop now");
        if after != before {
            let line = format!("  LINE {:?}", after.values().collect::<Vec<_>>());
            self.out.sent.push(line);
            self.out.lines += 1;
        }
        if after.len() > 1 { self.info("steps with two lines or more"); }
        if after.keys().any(|k| !k.contains("account")) { self.info("a line without an account"); }
        let (l, s) = (self.ex.login, self.sym);
        if !self.ex.untold[l][s] && self.shown() == 0 && self.b().position_proven() {
            self.ex.stop_gone[l][s] = false;
            self.ex.was_stop[l][s] = false;
            let b = self.b();
            if !b.exit_waits() && b.in_flight() == 0 && b.working_orders().is_empty() && b.unclear_closes().is_empty() {
                self.ex.asked[l][s] = false;
            }
        }
        if op.0 == DROP && self.b().entry_block().is_some_and(|b| format!("{b:?}").contains("not connected")) {
            self.ex.dropped.clear();
        }
        let here = key(self.ex.login, self.sym);
        let there = key(was.0, was.1);
        let gone_out = self.closes_now > 0;
        // The account level presses by itself, so any step may be a press there.
        let flat = (pressed || waited || !venue_level) && self.shown() == 0 && self.b().position_proven();
        let mut fresh = false;
        let refused = std::mem::take(&mut self.ex.refused);
        for Refused { id, why } in &refused {
            self.out.refusals += 1;
            let Some(meta) = self.ex.metas.get(id).cloned() else { continue };
            let of = key(meta.login, meta.sym);
            fresh |= of == here;
            let open = self.ex.accts[meta.login].net[meta.sym] != 0;
            let late = match (self.ex.now - meta.at >= 6000, open) {
                (true, true) => " (late, position open)",
                (false, true) => " (position open)",
                (true, false) => " (late, flat by then)",
                (false, false) => " (flat by then)",
            };
            if !after.contains_key(&of) && !(of == here && (gone_out || flat)) {
                let other = if of == here { "" } else { ", of another asset or account" };
                self.bad(format!("V1 {lvl}refusal not on the line: {why}{late}{other}"));
            }
        }
        // What the rule says about stops, once everything is read.
        let read = op.0 == PUMP && self.ex.connected && !self.ex.mute && !self.ex.out && !self.ex.hide_orders && !self.ex.hide_pos
            && !self.ex.withhold && !self.ex.unread_pos && self.ex.watching.as_deref() == Some(SYMS[self.sym]) && !gone_out && self.ex.inbox.is_empty();
        for l in 0..2 { for s in 0..2 {
            let k = key(l, s);
            let Some(line) = after.get(&k) else { continue };
            let (own, stop, gone, net) = (k == here, self.stop_rests(l, s), self.ex.stop_gone[l][s], self.ex.accts[l].net[s]);
            if net == 0 { continue }
            if own && !read || !own && !self.ex.inbox.is_empty() { continue }
            let kind = if self.ex.was_stop[l][s] { "a stop" } else { "orders, none a stop" };
            let place = if own { "watched" } else { "not watched" };
            if no_words(line) && gone && !stop {
                self.bad(format!("V4 {lvl}{place}: a flatten cancelled {kind}, no stop rests, not said"));
            }
            if !no_words(line) && stop && own {
                self.bad(format!("F1 {lvl}{place}: may have no stop, a stop rests"));
            } else if !no_words(line) && stop {
                self.info("accepted: not watched, may have no stop, a stop rests");
            }
            if !no_words(line) && !self.ex.asked[l][s] {
                self.bad(format!("F2 {lvl}{place}: says a flatten asked to cancel, none did since it was flat"));
            }
        } }
        let waits = self.b().exit_waits();
        if venue_level && waited && !waits && !pressed && !gone_out && !acked && self.shown() != 0 && !self.b().halted() && !after.keys().any(|k| k.contains(SYMS[self.sym])) {
            self.bad("V1 a waiting exit went without a close or a line".into());
        }
        let on_line = |t: u64| after.values().any(|l| l.contains(&format!("close order {t} ")));
        self.ex.dropped.retain(|(ticket, ..)| !on_line(*ticket));
        if let Some(d) = self.ex.dropped.iter().position(|d| d.3) {
            let (_, s, l, _) = self.ex.dropped.remove(d);
            if key(l, s) == here && here == there && (after == before || !after.contains_key(&here)) && !acked && !gone_out && !flat && self.ex.connected && !self.ex.out {
                let has = if after.contains_key(&here) { "; an older line stands" } else { "" };
                self.bad(format!("V1 {lvl}a dropped close was told and is not on the line{has}"));
            }
        }
        if pressed {
            self.ex.dropped.clear();
        }
        for (k, old) in &before {
            let mine = *k == here || *k == there;
            match after.get(k) {
                None if !acked && !(mine && (gone_out || flat)) => {
                    let other = if mine { "" } else { ", of another asset or account" };
                    self.bad(format!("V2 {lvl}the line goes at {}{other}", NAMES[op.0 as usize]));
                }
                None if !acked && !gone_out && self.ex.accts[self.ex.login].net[self.sym] != 0 => self.info("the line goes as proven flat, open at the broker"),
                Some(new) if new == old && *k == here && here == there && !fresh && venue_level => {
                    if gone_out {
                        self.bad("V3 the line stays after a close went out".into());
                    } else if flat && !(waited && waits) {
                        self.bad("V3 the line stays after an exit with nothing open, proven".into());
                    } else if pressed {
                        self.info("a press that sent nothing leaves the line");
                    }
                }
                _ => {}
            }
        }
    }
    fn settle(&mut self) {
        self.say("settle".into());
        if self.ex.login != 0 || self.sym != 0 || self.ex.out || !self.ex.connected {
            self.ex.dropped.clear();
        }
        self.ex.answers.clear();
        (self.ex.login, self.ex.out, self.ex.hide_pos, self.ex.withhold, self.ex.hide_orders, self.ex.unread_pos) = (0, false, false, false, false, false);
        if !self.ex.connected {
            self.run(Op(CONNECT, 0, 0));
        }
        for i in 0..14 {
            self.run(Op(PUMP, 2, 0));
            if i > 5 {
                self.ex.accts[0].orders.retain(|o| o.kind != "market" || !o.close || true);
                while let Some(at) = self.ex.accts[0].orders.iter().position(|o| o.kind == "market") {
                    self.ex.fill(at, 99);
                }
            }
        }
        let line = self.line().get(&format!("last exit on {}, account {}", SYMS[self.sym], LOGINS[0])).cloned();
        let sym = self.sym;
        if self.new && self.ex.stop_gone[0][sym] && self.ex.accts[0].net[sym] != 0 && !self.stop_rests(0, sym)
            && line.is_some_and(|l| !l.contains("no stop now")) {
            let kind = if self.ex.was_stop[0][sym] { "a stop" } else { "orders, none a stop" };
            self.bad(format!("V4 END: a flatten cancelled {kind}, no stop rests, still not said 12 s later"));
        }
        if self.new && matches!(self.sut, Sut::Venue(_)) && !self.ex.dropped.is_empty() && self.b().unclear_closes().is_empty() {
            self.bad("V1 a close the broker dropped was never on the line".into());
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn trade(id: u64, ms: i64, price: i64) -> Trade {
    Trade { agg_id: id, timestamp_ms: ms, price: Decimal::from(price), quantity: Decimal::ONE, side: Side::Buy }
}

fn play(seed: u64, ops: &[Op], account: bool, new: bool) -> Out {
    let mut world = World::new(seed, account, new);
    for op in ops {
        world.run(*op);
    }
    world.settle();
    std::mem::take(&mut world.out)
}

fn new_tree() -> bool {
    std::env::var("TREE").as_deref() == Ok("new")
}

fn hash(lines: &[String]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for l in lines {
        if l.starts_with("  !!") || l.starts_with("  LINE") {
            continue;
        }
        l.hash(&mut h);
    }
    h.finish()
}

fn shrink(seed: u64, mut ops: Vec<Op>, account: bool, kind: &str) -> Vec<Op> {
    let has = |ops: &[Op]| {
        std::panic::catch_unwind(|| play(seed, ops, account, true).bad.iter().any(|(k, _)| k == kind)).unwrap_or(false)
    };
    let mut size = ops.len() / 2;
    while size > 0 {
        let mut at = 0;
        while at + size <= ops.len() {
            let mut fewer = ops.clone();
            fewer.drain(at..at + size);
            if has(&fewer) { ops = fewer } else { at += 1 }
        }
        size = if size == 1 { 0 } else { size / 2 };
    }
    loop {
        let before = ops.len();
        let mut at = 0;
        while at < ops.len() {
            let mut fewer = ops.clone();
            fewer.remove(at);
            if has(&fewer) { ops = fewer } else { at += 1 }
        }
        if ops.len() == before { return ops }
    }
}

#[test]
fn sessions() {
    let get = |k: &str, or: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (from, count, threads) = (get("FROM", 0), get("COUNT", 200), 4_u64);
    let account = get("ACCOUNT", 0) == 1;
    let new = new_tree();
    if let Ok(list) = std::env::var("DUMP") {
        for seed in list.split(',').filter_map(|s| s.parse().ok()) {
            println!("DUMP {seed}");
            let out = play(seed, &ops(seed), account, new);
            for l in out.sent.iter().chain(&out.words) { println!("{l}"); }
        }
        return;
    }
    let path = std::env::var("HASHES").unwrap();
    let parts: Vec<_> = (0..threads).map(|t| std::thread::spawn(move || {
        let mut hashes = String::new();
        let mut total = Out::default();
        let (mut with, mut with_lines) = (0_u32, 0_u32);
        let mut kinds: BTreeMap<String, (u32, u64)> = BTreeMap::new();
        for seed in (from..from + count).filter(|s| s % threads == t) {
            let out = play(seed, &ops(seed), account, new);
            hashes += &format!("{seed} {:x} {:x}\n", hash(&out.sent), hash(&out.words));
            total.refusals += out.refusals;
            total.closes += out.closes;
            total.drops += out.drops;
            total.waits_dropped += out.waits_dropped;
            with += u32::from(out.refusals > 0);
            with_lines += u32::from(out.lines > 0);
            let mut heads = BTreeSet::new();
            for w in &out.words {
                let words: String = w.split_once(": ").unwrap().1.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).take(90).collect();
                heads.insert(words);
                if w.contains("it may be your protection") { heads.insert(if w.contains("these exits only add to") { "** stays, new words".into() } else { "** stays, old words".into() }); }
            }
            for h in heads { *total.info.entry(format!("toast {h}")).or_default() += 1; }
            for (n, l) in out.sent.iter().filter(|l| l.contains(". ") && !l.starts_with(' ')).enumerate() {
                if let Some(name) = l.split(' ').nth(1) { *total.info.entry(format!("op {name}")).or_default() += 1; }
            }
            for (k, n) in out.info { *total.info.entry(k).or_default() += n; }
            let mut seen = BTreeSet::new();
            for (k, _) in out.bad {
                if seen.insert(k.clone()) {
                    kinds.entry(k).or_insert((0, seed)).0 += 1;
                }
            }
        }
        (hashes, total, with, with_lines, kinds)
    })).collect();
    let mut all = String::new();
    let mut kinds: BTreeMap<String, (u32, Vec<u64>)> = BTreeMap::new();
    let mut sum = [0_u32; 6];
    let mut info: BTreeMap<String, u32> = BTreeMap::new();
    for part in parts {
        let (hashes, total, with, with_lines, found) = part.join().unwrap();
        all += &hashes;
        for (at, n) in [total.refusals, total.closes, total.drops, total.waits_dropped, with, with_lines].into_iter().enumerate() { sum[at] += n; }
        for (k, n) in total.info { *info.entry(k).or_default() += n; }
        for (k, (n, seed)) in found {
            let e = kinds.entry(k).or_default();
            e.0 += n;
            e.1.push(seed);
        }
    }
    std::fs::write(path, all).unwrap();
    println!("SUM account={account} new={new} sessions={count} refusals={} closes={} drops={} waits_dropped={} with_refusal={} with_line={}", sum[0], sum[1], sum[2], sum[3], sum[4], sum[5]);
    let mut info: Vec<_> = info.into_iter().collect(); info.sort_by_key(|(_, n)| std::cmp::Reverse(*n)); for (k, n) in info.iter().take(130) { println!("INFO {n} {k}"); }
    for (k, (n, _)) in &kinds { println!("KIND {n} {k}"); }
    std::panic::set_hook(Box::new(|_| {}));
    for (k, (n, seeds)) in &kinds {
        let best = seeds.iter().map(|s| (*s, shrink(*s, ops(*s), account, k))).min_by_key(|(_, o)| o.len()).unwrap();
        println!("EXAMPLE [{k}] seed {} {:?}", best.0, best.1);
        let out = play(best.0, &best.1, account, new);
        let mut start = false;
        for l in &out.sent {
            start |= l.starts_with("1. ");
            if l.contains("\"type\":\"watch\"") || !start { continue; }
            println!("  {}", l.chars().take(420).collect::<String>());
            if l.contains(k.as_str()) { break; }
        }
    }
}

#[test]
fn named_account() {
    let new = new_tree();
    let p = Op(PUMP, 0, 0);
    for (name, ops) in [("account: flatten by hand, link stalls, refused as expired", vec![Op(HANDFLAT, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), Op(TICK, 11, 0), Op(TICK, 4, 0), Op(ACCEPT, 9, 0), p, p]),
        ("account: flatten, Close, Close again, both refused", vec![Op(HANDFLAT, 0, 0), p, Op(HANDCLOSE, 0, 0), Op(HANDCLOSE, 0, 0), Op(ANSWER, 0, 0), Op(ANSWER, 0, 0), p, p]),
        ("account: flatten, close never received", vec![Op(HANDFLAT, 0, 0), p, Op(CUT, 9, 0), Op(CONNECT, 0, 0), p, p])] {
        let seed = (0..9999).find(|s| { let w = World::new(*s, true, new); w.ex.accts[0].net == [2, 1] && w.ex.accts[0].orders.len() == 1 && matches!(&w.sut, Sut::Account(_, None)) }).unwrap();
        println!("NAMED {name}");
        let mut world = World::new(seed, true, new);
        for op in ops { world.run(op); }
        let mut start = false;
        for l in world.out.sent.iter().chain(&world.out.words) {
            start |= l.starts_with("1. ");
            if start && !l.contains("\"type\":\"watch\"") { println!("  {}", l.chars().take(420).collect::<String>()); }
        }
        println!("NAMED-BAD {:?}", world.out.bad);
    }
}

#[test]
fn named() {
    let new = new_tree();
    let _ = std::fs::create_dir_all(std::env::temp_dir());
    let p = Op(PUMP, 0, 0);
    let cases: Vec<(&str, u64, Vec<Op>)> = vec![
        // The bridge hangs 7 s inside the request, then refuses it as expired.
        ("late: flatten, stop gone, bridge hangs, refuses as expired", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), Op(TICK, 11, 0), Op(TICK, 4, 0), Op(ACCEPT, 9, 0), p, p]),
        ("late: close, bridge hangs, refuses as expired", 0, vec![Op(CLOSE, 0, 0), Op(TICK, 11, 0), Op(TICK, 4, 0), Op(ACCEPT, 9, 0), p, p]),
        ("cut: close never received, same bridge", 0, vec![Op(CLOSE, 0, 0), Op(CUT, 9, 0), Op(CONNECT, 0, 0), p, p]),
        ("cut: flatten's close never received", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), Op(CUT, 9, 0), Op(CONNECT, 0, 0), p, p]),
        ("two assets, both refused after the switch", 0, vec![Op(ANSWER, 0, 0), Op(ANSWER, 0, 0), Op(CLOSE, 0, 0), Op(SYMBOL, 0, 0), Op(STATE, 0, 0), p, p, Op(CLOSE, 0, 0), p]),
        ("grown after a flatten, then dropped", 0, vec![Op(FLATTEN, 0, 0), p, Op(ACCEPT, 9, 0), Op(MARKET, 0, 0), p, Op(FILL, 1, 0), p, Op(CLOSE, 0, 0), p, Op(DROP, 0, 0), p]),
    ];
    let a = |n: i64, at: i64| Op(ANSWER, n, at);
    let s = Op(SYMBOL, 0, 0);
    let mut cases = cases;
    cases.extend([
        ("E: Close, Close, half filled, the rest refused as nothing to close", 0, vec![Op(CLOSE, 0, 0), Op(CLOSE, 0, 0), a(3, 1), Op(ACCEPT, 9, 0), Op(FILL, 0, 0), Op(STATE, 0, 0), p, Op(CLOSE, 0, 0), p]),
        ("D: two assets refused, back and closed one by one", 0, vec![a(0, 0), Op(CLOSE, 0, 0), p, s, p, a(0, 0), Op(CLOSE, 0, 0), p, s, p, Op(CLOSE, 0, 0), p, s, p, Op(CLOSE, 0, 0), p]),
        ("flatten refused, new stop placed, then cancelled", 0, vec![Op(FLATTEN, 0, 0), a(0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, Op(REST, 1, 1), p, p, Op(CANCEL, 0, 0), p, p]),
        ("flatten refused, new stop refused", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, a(0, 0), Op(REST, 1, 1), p, p]),
        ("flatten refused, stop of the position set", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, Op(SLTP, 0, 0), p, p, s, p, s, p]),
        ("flatten whose cancel is refused", 0, vec![a(0, 0), Op(FLATTEN, 0, 0), p, p, a(0, 0), Op(CLOSE, 0, 0), p, p]),
        ("flatten refused, acknowledged, Close refused", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, Op(ACK, 0, 0), a(0, 0), Op(CLOSE, 0, 0), p, p]),
        ("flatten refused, flat by a stop, long again, Close refused", 0, vec![Op(FLATTEN, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, Op(SLHIT, 0, 0), p, p, Op(MARKET, 1, 0), p, Op(FILL, 0, 0), p, a(0, 0), Op(CLOSE, 0, 0), p, p]),
    ]);
    cases.extend([
        ("N1: the stop fills, Close, away and back, refused as nothing to close", 0, vec![Op(FILL, 0, 0), Op(CLOSE, 0, 0), s, s, Op(STATE, 0, 0), p, p]),
        ("N1 late: the same, the bridge hangs until the app gave up", 0, vec![Op(FILL, 0, 0), Op(CLOSE, 0, 0), s, s, Op(TICK, 11, 0), Op(TICK, 4, 0), Op(STATE, 0, 0), Op(ACCEPT, 9, 0), p, p]),
        ("N1 late: the deal is read first, then the bridge hangs", 0, vec![Op(FILL, 0, 0), Op(CLOSE, 0, 0), s, s, Op(STATE, 0, 0), Op(TICK, 11, 0), Op(TICK, 4, 0), Op(ACCEPT, 9, 0), p, p]),
        ("N1 cut: the deal is read first, then the link is cut and the close never received", 0, vec![Op(FILL, 0, 0), Op(CLOSE, 0, 0), s, s, Op(STATE, 0, 0), Op(CUT, 9, 0), Op(CONNECT, 0, 0), p, p]),
        ("N1 late, no other asset: the stop fills, Close, the bridge hangs", 0, vec![Op(FILL, 0, 0), Op(CLOSE, 0, 0), Op(TICK, 11, 0), Op(TICK, 4, 0), Op(STATE, 0, 0), Op(ACCEPT, 9, 0), p, p]),
        ("dropped by the broker while another asset is shown, back, Close", 0, vec![Op(CLOSE, 0, 0), p, s, Op(STATE, 0, 0), Op(DROP, 0, 0), p, s, p, p, Op(HANDCLOSE, 0, 0), p]),
        ("flat with a limit and a stop, flatten, the limit fills first, the close is refused", 0, vec![Op(CLOSE, 0, 0), Op(CANCEL, 0, 0), p, Op(FILL, 0, 0), p, Op(REST, 0, 8), Op(REST, 0, 1), p, Op(FLATTEN, 0, 0), Op(FILL, 0, 0), Op(ACCEPT, 9, 0), Op(STATE, 0, 0), a(0, 0), p, p, p]),
    ]);
    for (name, _, ops) in cases {
        // A seed whose first position is long 2 with its stop resting.
        for names in [true, false] {
        let seed = (0..9999).find(|s| { let w = World::new(*s, false, new); w.ex.names == names && w.ex.accts[0].net == [2, 1] && w.ex.accts[0].orders.len() == 1 }).unwrap();
        println!("NAMED {name}, deals name their request {names}");
        let out = play(seed, &ops, false, new);
        let mut start = false;
        for l in &out.sent {
            start |= l.starts_with("1. ");
            if l == "settle" { break; }
            if start && !l.contains("\"type\":\"watch\"") { println!("  {}", l.chars().take(420).collect::<String>()); }
        }
        println!("NAMED-BAD {:?}", out.bad);
        }
    }
}
