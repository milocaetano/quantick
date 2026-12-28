#![allow(warnings, clippy::all, clippy::pedantic, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
//! A press to close while the terminal wrongly lists no position: the adapter and the
//! account over an exchange that knows the true position. A session is a script of numbers
//! drawn before it runs, so that the tree before the change can run the same one and a
//! failure can be cut down. `serve` answers scripts for the other tree.
use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle};
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::ToastKind;
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::{BracketTarget, ClosedTrade, OrderId, OrderIntent, VenueEvent, VenueNotice};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
quantick_test_support::scratch!();

const NEW: bool = true; //@NEW
fn on_panel(a: &PaperAccount, unlisted: bool) -> Option<String> { if unlisted { return None } a.broker().and_then(|b| b.reconcile().unacked().find(|m| m.is_unsent()).map(ToString::to_string)) } //@PANEL
fn unlisted_on_panel(a: &PaperAccount) -> bool { on_panel(a, true).is_some() }

const SYMBOL: &str = "WINZ26";
const MAGIC: u64 = 7_710_001;
const T0: i64 = 1_800_000_000_000;
const BEAT: i64 = 2_000;
fn d(v: i64) -> Decimal { Decimal::from(v) }
fn side(s: i64) -> Side { if s > 0 { Side::Buy } else { Side::Sell } }

// ---------------------------------------------------------------- the exchange

#[derive(Debug, Clone)]
struct Ord { ticket: u64, left: i64, kind: &'static str, price: i64, close: bool, tag: String, born: usize }
struct Deal { line: Value, due: usize }
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pos { net: i64, ticket: u64, identity: u64, life: u32 }

struct Ex {
    bridge: FakeBridgeHandle,
    now: i64,
    pos: Pos,
    lives: u32,
    tickets: u64,
    queue: Vec<Ord>,
    deals: Vec<Deal>,
    deals_sent: usize,
    ended: Vec<(u64, &'static str)>,
    states: usize,
    hist: Vec<Pos>,
    list_late: usize,
    deal_late: usize,
    /// 1: lists no position. 2: nor an order.
    wrong: u8,
    /// This many looks of the bridge itself find no position.
    blind: usize,
    /// The next answers to a submit or close: 0 refused, 1 timed out and gone, 2 timed out and out 4 s later, 3 no ticket.
    answers: VecDeque<i64>,
    late: Vec<(i64, i64, bool, String)>,
    logged_out: bool,
    other: bool,
    linked: bool,
    watching: Option<String>,
    cache: BTreeMap<String, Value>,
    inbox: VecDeque<Value>,
    processes: u32,
    log: Vec<String>,
    /// Closes that reached the exchange: (volume, life, open then, waiting closes before it).
    closes: Vec<(i64, u32, i64, i64, String, Vec<String>)>,
    /// Closes answered with "nothing to close".
    refused: Vec<String>,
    /// The tag of the order that opened the position, and the state it was in.
    opened_by: String,
    opened_at: usize,
    opened_deal: usize,
    /// Closes that turned or opened a position when they filled.
    crossed: usize,
    last_deal: usize,
    /// The position last listed to the app.
    listed: Option<Pos>,
    /// Which of `hist` was listed last: lists come in order.
    at: usize,
    /// The terminal's order that fills in parts.
    part: Option<u64>,
}

impl Ex {
    fn new(bridge: FakeBridgeHandle, net: i64) -> Self {
        Self {
            bridge, now: 0, pos: Pos { net, ticket: 77, identity: 77, life: 1 }, lives: 1, tickets: 900, queue: vec![], deals: vec![], deals_sent: 0,
            ended: vec![], states: 0, hist: vec![], list_late: 0, deal_late: 0, wrong: 0, blind: 0, answers: VecDeque::new(), late: vec![],
            logged_out: false, other: false, linked: true, watching: None, cache: BTreeMap::new(), inbox: VecDeque::new(), processes: 1, log: vec![], closes: vec![], refused: vec![], opened_by: String::new(), opened_at: 0, opened_deal: 0, crossed: 0, last_deal: 0, listed: None, at: 0, part: None,
        }
    }
    fn ticket(&mut self) -> u64 { self.tickets += 1; self.tickets }
    fn accept(&mut self) { while let Some(r) = self.inbox.pop_front() { self.answer(&r) } }
    fn answer(&mut self, r: &Value) {
        let id = r["id"].as_str().unwrap().to_owned();
        let mut line = if let Some(known) = self.cache.get(&id) { known.clone() }
            else if r["replay_only"] == true { json!({"retcode": null, "unknown": true, "error": "never received: not executed"}) }
            else { self.execute(r, &id) };
        line["type"] = json!("reply");
        line["id"] = json!(id);
        self.cache.insert(id, line.clone());
        self.bridge.push(&line);
    }
    fn done(ticket: u64) -> Value { json!({"retcode": 10009, "comment": "done", "order": ticket, "deal": 0, "volume": "0", "price": "0", "cached": false}) }
    fn execute(&mut self, r: &Value, id: &str) -> Value {
        let kind = r["type"].as_str().unwrap().to_owned();
        match kind.as_str() {
            "watch" => {
                let w = r["symbol"].as_str().map(str::to_owned);
                if w != self.watching { self.deals_sent = 0; self.ended.clear(); }
                self.watching = w;
                return json!({"retcode": null});
            }
            "submit" | "close" | "cancel" => {}
            _ => return Self::done(0),
        }
        if self.other || self.logged_out { self.log.push(format!("{kind} on another login")); return json!({"retcode": 10006, "comment": "Request rejected", "order": 0}); }
        if r["expires_ms"].as_i64().is_some_and(|at| self.now >= at) { self.log.push(format!("{kind} expired")); return json!({"retcode": null, "error": "expired: not executed"}); }
        if kind == "cancel" {
            let ticket = r["order"].as_u64().unwrap();
            let Some(at) = self.queue.iter().position(|o| o.ticket == ticket) else { self.log.push("cancel of nothing".into()); return json!({"retcode": 10013, "comment": "Invalid request", "order": 0}) };
            let o = self.queue.remove(at);
            self.log.push(format!("cancelled {}", o.left));
            self.ended.push((ticket, "canceled"));
            return Self::done(ticket);
        }
        let volume: i64 = r["volume"].as_str().unwrap().parse::<Decimal>().unwrap().to_i64().unwrap_or(i64::MAX);
        let close = kind == "close";
        let signed = if close {
            let blind = self.blind > 0;
            if blind { self.blind -= 1 }
            let asked = r["position"].as_u64().unwrap();
            if blind || self.wrong > 0 || self.pos.net == 0 || asked != self.pos.ticket {
                self.log.push(format!("close {volume} of #{asked} found nothing (open {})", self.pos.net));
                self.refused.push(id.to_owned());
                return json!({"retcode": null, "error": format!("position {asked} is not open: nothing to close"), "cached": false});
            }
            -self.pos.net.signum() * volume.min(self.pos.net.abs())
        } else if r["side"] == "buy" { volume } else { -volume };
        let order: &'static str = match r["kind"].as_str().unwrap_or("market") { "limit" => "limit", "stop" => "stop", _ => "market" };
        let price = r["price"].as_str().and_then(|p| p.parse::<Decimal>().ok()).and_then(|p| p.to_i64()).unwrap_or(10_000);
        match self.answers.pop_front() {
            None => { self.log.push(format!("{kind} {signed}")); Self::done(self.enqueue(signed, close, order, price, id)) }
            Some(3) => { self.log.push(format!("{kind} {signed} without a ticket")); self.enqueue(signed, close, order, price, id); Self::done(0) }
            Some(0) => { self.log.push(format!("{kind} {signed} refused")); json!({"retcode": 10006, "comment": "Request rejected", "order": 0}) }
            Some(way) => {
                self.log.push(format!("{kind} {signed} timed out, goes out {}", way == 2));
                if way == 2 && order == "market" { self.late.push((self.now + 4_000, signed, close, id.to_owned())) }
                json!({"retcode": 10012, "comment": "Request timed out", "order": 0})
            }
        }
    }
    fn enqueue(&mut self, left: i64, close: bool, kind: &'static str, price: i64, tag: &str) -> u64 {
        if close {
            let waiting = self.queue.iter().filter(|o| o.close).map(|o| o.left.abs()).sum();
            let beside = self.queue.iter().filter(|o| o.close).map(|o| o.tag.clone()).collect();
            self.closes.push((left.abs(), self.pos.life, self.pos.net, waiting, tag.to_owned(), beside));
        }
        let ticket = self.ticket();
        self.queue.push(Ord { ticket, left, kind, price, close, tag: tag.to_owned(), born: self.states });
        ticket
    }
    fn deal(&mut self, order: u64, signed: i64, reason: &str, magic: u64, tag: &str, close: bool) {
        let before = self.pos.net;
        let net = before + signed;
        let turned = net != 0 && before != 0 && net.signum() != before.signum();
        let entry = if before == 0 || before.signum() == signed.signum() { "in" } else if turned { "inout" } else { "out" };
        if close && entry != "out" { self.crossed += 1; self.log.push("CROSSED".into()) }
        if before == 0 || turned { self.pos.ticket = order; self.lives += 1; self.pos.life = self.lives; self.opened_by = tag.to_owned(); self.opened_at = self.states; self.opened_deal = self.deals.len(); }
        if before == 0 { self.pos.identity = order }
        self.pos.net = net;
        self.log.push(format!("[{reason} {signed}: {before} to {net}]"));
        let ticket = self.ticket();
        self.last_deal = self.states;
        self.deals.push(Deal { due: self.states + 1 + self.deal_late, line: json!({
            "ticket": ticket, "order": order, "position_id": self.pos.identity, "side": if signed > 0 { "buy" } else { "sell" }, "entry": entry, "reason": reason,
            "volume": signed.abs().to_string(), "price": "10000", "magic": magic, "comment": tag, "time_msc": 0,
        })});
    }
    fn fill(&mut self, at: usize, most: i64) {
        let o = self.queue[at].clone();
        let part = o.left.signum() * o.left.abs().min(most);
        self.deal(o.ticket, part, "expert", MAGIC, &o.tag, o.close);
        self.queue[at].left -= part;
        if self.queue[at].left == 0 { self.queue.remove(at); self.ended.push((o.ticket, "filled")); }
    }
    fn fill_market(&mut self) { while let Some(at) = self.queue.iter().position(|o| o.kind == "market") { self.fill(at, i64::MAX) } }
    fn outside(&mut self, signed: i64, reason: &str, magic: u64) { if signed != 0 { let t = self.ticket(); self.deal(t, signed, reason, magic, "", false) } }
    fn part(&mut self, signed: i64, fresh: bool) {
        let order = match self.part { Some(o) if !fresh => o, _ => self.ticket() };
        self.part = Some(order);
        self.deal(order, signed, "client", MAGIC, "", false);
    }
    fn new_session(&mut self, same: bool) -> String {
        self.inbox.clear(); self.ended.clear(); self.deals_sent = 0; self.watching = None; self.linked = true;
        if !same { self.cache.clear(); self.processes += 1 }
        format!("bridge-{}", self.processes)
    }
    fn told_net(&self) -> i64 {
        let late: i64 = self.deals[self.deals_sent..].iter().map(|x| { let v: i64 = x.line["volume"].as_str().unwrap().parse().unwrap(); if x.line["side"] == "buy" { v } else { -v } }).sum();
        self.pos.net - late
    }
    /// Every deal made so far was in a state already.
    fn all_told(&self) -> bool { self.deals_sent == self.deals.len() }
    fn state(&mut self) {
        let due: Vec<_> = self.late.iter().filter(|l| l.0 <= self.now).cloned().collect();
        self.late.retain(|l| l.0 > self.now);
        for (_, signed, close, tag) in due { self.log.push(format!("late {signed}")); self.enqueue(signed, close, "market", 10_000, &tag); }
        self.states += 1;
        self.hist.push(self.pos);
        let Some(symbol) = self.watching.clone().filter(|s| s == SYMBOL) else { return };
        if !self.linked { return }
        let account = |login: u64| json!({"login": login, "server": "Broker-1", "company": "Broker Ltd", "trade_mode": "demo", "margin_mode": "exchange", "balance": "100000.00", "currency": "BRL"});
        if self.logged_out || self.other {
            self.bridge.push(&json!({"type": "state", "symbol": symbol, "account": if self.other { account(7) } else { Value::Null }, "halted": false,
                "positions": [], "orders": [], "deals": [], "closed_orders": [], "own_elsewhere": []}));
            return;
        }
        self.at = self.at.max(self.hist.len().saturating_sub(1 + self.list_late));
        let p = self.hist[self.at];
        let positions = if p.net == 0 || self.wrong > 0 { vec![] } else { vec![json!({
            "ticket": p.ticket, "identifier": p.identity, "side": if p.net > 0 { "buy" } else { "sell" }, "volume": p.net.abs().to_string(),
            "price_open": "10000", "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0 })] };
        if self.wrong == 0 && p.net != 0 { self.listed = Some(p) }
        let shown: Vec<Ord> = if self.wrong == 2 { vec![] } else { self.queue.clone() };
        let orders: Vec<Value> = shown.iter().map(|o| json!({
            "ticket": o.ticket, "side": if o.left > 0 { "buy" } else { "sell" }, "kind": o.kind, "volume": o.left.abs().to_string(), "price": o.price.to_string(),
            "sl": null, "tp": null, "magic": MAGIC, "time_setup_msc": 0, "comment": o.tag })).collect();
        let (later, ended): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ended).into_iter().partition(|(t, _)| shown.iter().any(|o| o.ticket == *t));
        self.ended = later;
        let ended: Vec<Value> = ended.iter().map(|(t, s)| json!({"ticket": t, "state": s})).collect();
        let deals: Vec<Value> = self.deals[self.deals_sent..].iter().take_while(|x| x.due <= self.states).map(|x| x.line.clone()).collect();
        self.deals_sent += deals.len();
        self.bridge.push(&json!({"type": "state", "symbol": symbol, "account": account(1_234_567), "halted": false,
            "positions": positions, "orders": orders, "deals": deals, "closed_orders": ended, "own_elsewhere": []}));
    }
}

// ---------------------------------------------------------------- the session

#[derive(Debug, Clone, Copy, PartialEq)]
struct Op(u8, i64, i64);
type Script = Vec<Op>;
fn text(s: &Script) -> String { s.iter().map(|o| format!("{},{},{}", o.0, o.1, o.2)).collect::<Vec<_>>().join(";") }
fn parse(t: &str) -> Script { t.trim().split(';').map(|o| { let v: Vec<i64> = o.split(',').map(|x| x.parse().unwrap()).collect(); Op(v[0] as u8, v[1], v[2]) }).collect() }
fn words(s: &Script) -> String {
    s.iter().map(|o| { let (a, b) = (o.1, o.2); match o.0 {
        0 => format!("hold {a}{}", if b == 1 { ", day-loss rule" } else { "" }), 1 => format!("exit stop {a}"), 2 => format!("exit limit {a}"), 3 => format!("market {a}"), 4 => format!("limit {a}"),
        5 => "Close".into(), 6 => format!("Close part {a}"), 7 => "flatten by hand".into(), 8 => "lock flattens".into(), 9 => format!("{a} states"),
        10 => ["list right", "list shows no position", "list shows no position, no order"][a as usize].into(), 11 => format!("list {a} late"), 12 => format!("deals {a} late"),
        13 => format!("order #{a} fills {b}"), 14 => "market orders fill".into(), 15 => format!("terminal takes off {a}{}", if b == 1 { " own magic" } else { "" }),
        16 => format!("terminal adds {a}{}", if b == 1 { " own magic" } else { "" }), 17 => "terminal turns it".into(), 18 => "protective stop closes".into(), 19 => format!("link lost {a} ms, same bridge {}", b == 1),
        20 => format!("logged out {a} states"), 21 => format!("another login {a} states"), 22 => format!("app restarts, same bridge {}", b == 1), 23 => "acknowledge".into(), 24 => format!("cancel #{a} by hand"),
        25 => format!("bridge finds nothing {a}x"), 26 => "bridge answers".into(), 27 => "lock the day".into(), 28 => format!("next order {}", ["refused", "timed out", "timed out, out 4 s later", "taken without a ticket"][a as usize]),
        29 => format!("a terminal order fills {a}{}", if b == 1 { ", a new one" } else { " more" }), 31 => "day loss reached".into(), _ => format!("{o:?}") } }).collect::<Vec<_>>().join("; ")
}

/// What a press asked for, till something newer replaces it.
#[derive(Debug, Clone)]
struct Press { shown_life: Option<u32>, more: i64, unknown: i64, all: bool, net: i64, life: u32, pending: i64, owed: i64, closed: i64, toasts: usize, lock: bool, ended_well: bool, at: i64, no: usize, during: bool, on_way: BTreeMap<String, i64>, untold: bool, stale: bool, beside: bool, asked: usize }

struct S {
    a: PaperAccount, x: Ex, lock: LockHandle, dir: std::path::PathBuf, now: i64, run: u32,
    said: Vec<String>, panel: Option<String>,
    press: Option<Press>,
    closes_seen: usize, deals_seen: usize,
    kinds: BTreeMap<String, String>,
    hash: std::collections::hash_map::DefaultHasher,
    sent: Vec<String>,
    /// When and what, each request.
    asked: Vec<(i64, u64, bool)>,
    /// The first close of each, that was refused; by id.
    root: BTreeMap<String, (i64, u64)>, last_refused: Option<String>,
    /// Presses so far; under which one each close was sent; the closes the app sent again by itself.
    presses: usize, owner: usize, under: BTreeMap<String, usize>, again: BTreeSet<String>,
    refused_seen: usize, refused_shown: usize, told_refused: usize, replaced: Option<String>,
    /// The waiting exit had its close refused, or waited for the list.
    resends: bool,
    /// For each judged close: when its press was, and whether an app resend is in it.
    marks: BTreeMap<String, (usize, Option<(i64, u64)>)>,
    exits: BTreeSet<String>,
    ids: BTreeMap<OrderId, String>,
    hand_cancelled: BTreeSet<String>,
    /// Request ids of orders sent before the last flatten: it takes them.
    flat_takes: bool,
    locked: bool, auto: bool,
    /// States in a row with nothing listed, nothing on its way and nothing else happening.
    clean: usize,
    /// What was said when the list last became empty.
    missing_from: Option<usize>,
    right_clean: usize,
    story: Vec<String>,
    count: BTreeMap<&'static str, usize>,
    trace: bool,
}

fn app(dir: &std::path::Path, lock: &LockHandle, run: u32) -> (PaperAccount, FakeBridgeHandle) {
    let (link, bridge) = FakeBridge::new();
    let v = Mt5Venue::new(BrokerConfig { symbol: SYMBOL.into(), magic: MAGIC, deviation_points: 10, session_tag: format!("s{run}") }, Box::new(link));
    let mut a = PaperAccount::with_trades_dir(dir.join("paper"));
    a.set_symbol(SYMBOL);
    a.set_trading_lock(lock.clone());
    a.set_lock_asset("WIN");
    a.attach_broker(Box::new(v));
    a.seed(&Trade { agg_id: 1, timestamp_ms: T0, price: d(10_000), quantity: d(1), side: Side::Buy });
    (a, bridge)
}
fn lost(points: i64) -> ClosedTrade { ClosedTrade::new(Side::Buy, d(1), d(10_000), d(10_000 - points), T0, T0 + 1) }

const WORD: [&str; 17] = ["NOT", "refused", "rejected", "Rejected", "no position", "No position", "nothing to close", "check the terminal", "press again", "not sent", "no clear answer", "blocked", "no open position", "check what is left", "nothing was sent", "carries over", "flatten again to send another"];

impl S {
    fn start(dir: &std::path::Path, net: i64, loss: bool, trace: bool) -> Self {
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = loss;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(T0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let (a, bridge) = app(dir, &lock, 1);
        bridge.connect("bridge-1");
        let mut s = Self { a, x: Ex::new(bridge, net), lock, dir: dir.to_path_buf(), now: T0, run: 1, said: vec![], panel: None, press: None, closes_seen: 0, deals_seen: 0, kinds: BTreeMap::new(),
            hash: Default::default(), sent: vec![], asked: vec![], root: BTreeMap::new(), last_refused: None, presses: 0, owner: 0, under: BTreeMap::new(), again: BTreeSet::new(), refused_seen: 0, refused_shown: 0, told_refused: 0, replaced: None, resends: false, marks: BTreeMap::new(), exits: BTreeSet::new(), ids: BTreeMap::new(), hand_cancelled: BTreeSet::new(), flat_takes: false, locked: false, auto: false, clean: 0, missing_from: None, right_clean: 0,
            story: vec![], count: BTreeMap::new(), trace };
        s.poll();
        s.states(3);
        s
    }
    fn hit(&mut self, k: &'static str) { *self.count.entry(k).or_default() += 1 }
    fn bad(&mut self, k: &str, why: String) { let n = self.now - T0; self.kinds.entry(k.to_owned()).or_insert(format!("at {n} ms: {why}")); if self.trace { self.story.push(format!("{n} !! {k}: {why}")) } }
    /// The same for a close, with where it came from.
    fn bad_close(&mut self, k: &str, why: String, resend: bool, id: &str) {
        let at = self.press.as_ref().map_or(0, |p| p.at);
        let sub = self.press.as_ref().map_or("", |p| {
            if self.said[p.toasts.min(self.said.len())..].iter().any(|t| t.contains("a second close was sent")) { "asked for twice, told so" }
            else if p.stale { "a deal not told at the press" }
            else if p.beside && p.during { "press beside the app's close on its way" }
            else if p.during { "press while the app's exit waited" }
            else { "the app's own" }
        });
        let k = if resend { format!("{k} ~i {sub}") } else { format!("{k} ~ii") };
        let root = self.root.get(id).copied().filter(|_| self.again.contains(id));
        self.marks.entry(k.clone()).or_insert((self.press.as_ref().map_or(0, |p| p.asked), root));
        self.bad(&k, format!("{why}, press at {} ms", at - T0));
    }
    /// Whether an exit the app sends again by itself waits, or its close is on its way.
    fn resend_open(&self) -> bool {
        (self.waits() && self.resends) || self.x.inbox.iter().any(|r| r["type"] == "close" && r["id"].as_str().is_some_and(|i| self.again.contains(i)))
            || self.x.queue.iter().any(|o| o.close && self.again.contains(&o.tag))
    }
    fn look_refused(&mut self) {
        while self.refused_seen < self.x.refused.len() {
            if self.under.get(&self.x.refused[self.refused_seen]) == Some(&self.owner) { self.resends = true; self.last_refused = Some(self.x.refused[self.refused_seen].clone()); }
            self.refused_seen += 1;
        }
    }
    fn look(&mut self) {
        // What stands in the Trading panel is said, under whatever toast.
        let panel = on_panel(&self.a, false);
        if panel != self.panel { if let Some(p) = &panel { if self.trace { self.story.push(format!("{} panel: {p}", self.now - T0)) } self.said.push(format!("panel: {p}")) } self.panel = panel }
        if NEW && self.x.inbox.is_empty() && self.x.refused.len() > self.refused_shown {
            self.refused_shown = self.x.refused.len();
            if on_panel(&self.a, false).is_none() { self.bad("UNSEEN a refused close is not on the panel", format!("{:?}", self.x.refused.last())) }
        }
        self.look_refused();
        if self.waits() && self.shown() == 0 && !self.proven() && self.x.inbox.is_empty() && self.x.queue.iter().all(|o| o.kind != "market") { self.resends = true }
        if !self.waits() && !self.x.inbox.iter().any(|r| r["type"] == "close") { self.resends = false }
    }
    fn shown(&self) -> i64 { self.a.position_summary().map_or(0, |o| o.quantity.to_i64().unwrap() * if o.side == Side::Buy { 1 } else { -1 }) }
    fn waits(&self) -> bool { self.a.broker().is_some_and(|b| b.exit_waits()) }
    fn proven(&self) -> bool { self.a.broker().is_none_or(|b| b.position_proven()) }

    /// Take what the app sent off the wire and what it said, and judge both.
    fn drain(&mut self, hand: bool) {
        let told = self.x.all_told();
        for line in self.x.bridge.take_sent() {
            let kind = line["type"].as_str().unwrap().to_owned();
            line.to_string().hash(&mut self.hash);
            self.now.hash(&mut self.hash);
            let mut one = std::collections::hash_map::DefaultHasher::new();
            line.to_string().hash(&mut one);
            let one = one.finish();
            let mut own_id = String::new();
            let mut resend = self.press.as_ref().is_some_and(|p| p.during);
            if kind == "close" {
                let id = line["id"].as_str().unwrap().to_owned();
                own_id = id.clone();
                let root = self.last_refused.as_ref().filter(|_| !hand && self.resends).and_then(|r| self.root.get(r)).copied().unwrap_or((self.now, one));
                self.root.insert(id.clone(), root);
                if !hand && self.resends { self.again.insert(id.clone()); resend = true }
                self.under.insert(id, self.presses);
            }
            self.asked.push((self.now, one, resend && kind == "close"));
            let short = format!("{kind} {}{}{}{}", line["side"].as_str().unwrap_or(""), line["volume"].as_str().unwrap_or(""), line["order"].as_u64().map_or(String::new(), |o| format!(" order #{o}")), line["position"].as_u64().map_or(String::new(), |o| format!(" of #{o}")));
            if self.trace { self.story.push(format!("{} sent{}: {short}", self.now - T0, if hand { " at the press" } else { "" })) }
            self.sent.push(short);
            if kind == "cancel" && !hand {
                if !self.flat_takes { self.hit("exits or entries the lock cancelled") }
                let o = self.x.queue.iter().find(|o| Some(o.ticket) == line["order"].as_u64()).cloned();
                if let Some(o) = o && !self.hand_cancelled.contains(&o.tag) && !self.flat_takes && !self.auto && self.x.pos.net != 0 && o.left.signum() == -self.x.pos.net.signum() {
                    if self.x.states - self.x.opened_at <= 1 && !told { self.bad("cancel of an exit whose position opened within one state", format!("order {} with {} open", o.left, self.x.pos.net)) }
                    else if told { self.bad("CANCEL an exit taken with its position open", format!("order {} with {} open", o.left, self.x.pos.net)) }
                    else { self.bad("CANCEL of an exit with its position open, beside a deal not told", format!("order {} with {} open", o.left, self.x.pos.net)) }
                }
            }
            if kind == "close" && !hand && self.x.pos.net == 0 && told && self.x.list_late == 0 && self.right_clean > 0 { self.bad("CLOSE of nothing sent by itself", String::new()) }
            if kind != "watch" { self.clean = 0 }
            if kind == "close" && line["position"].as_u64() == Some(self.x.pos.ticket) && self.x.pos.net != 0 && !self.auto {
                let pos = self.x.pos;
                let v = line["volume"].as_str().unwrap().parse::<Decimal>().unwrap().to_i64().unwrap_or(i64::MAX).min(pos.net.abs());
                let unanswered: i64 = self.x.inbox.iter().filter(|r| r["type"] == "close").map(|r| r["volume"].as_str().unwrap().parse::<Decimal>().unwrap().to_i64().unwrap_or(0)).sum();
                match self.press.clone() {
                    None => self.bad("OTHER a close nobody pressed for", format!("{v}")),
                    Some(p) if p.on_way.contains_key(&self.x.opened_by) && p.closed + unanswered + v <= p.on_way[&self.x.opened_by].max(p.net.abs() + p.more) => self.hit("closes of what an own order on its way at the press opened"),
                    Some(p) if p.shown_life.is_some_and(|life| life != pos.life) => self.bad_close("OTHER position's close sent than the one on screen at the press", format!("{v} of {}, life {}, pressed at {:?}", pos.net, pos.life, p), resend, &own_id),
                    Some(p) if p.life != pos.life && p.shown_life.is_none() => self.bad_close("OTHER position's close sent than the one open at the press, none on screen", format!("{v} of {}, life {}, pressed at {:?}", pos.net, pos.life, p), resend, &own_id),
                    Some(p) if p.closed + p.pending + unanswered + v > p.net.abs() + p.more => self.bad_close("OVER more sent to close than was open or on its way at the press", format!("{v} of {}, pressed at {:?}, unanswered {unanswered}", pos.net, p), resend, &own_id),
                    _ => {}
                }
            }
            self.x.inbox.push_back(line);
        }
        if let Some(t) = self.a.take_toast() {
            // The window paints it at once: a second press answers it.
            self.a.toast_painted(ToastKind::PressAgain, &t);
            if self.trace { self.story.push(format!("{} toast (open {}, shown {}): {t}", self.now - T0, self.x.pos.net, self.shown())) }
            if t.contains("NOT") && (t.contains("was waiting") || t.contains("of the exit was sent")) && self.x.pos.net == 0 && told && self.right_clean > 0 { self.bad("said that an exit was not sent with nothing open", t.clone()) }
            self.said.push(t);
        }
    }
    /// What reached the exchange since the last look, against the last press.
    fn judge(&mut self) {
        while self.closes_seen < self.x.closes.len() {
            let (volume, life, net, waiting, tag, beside) = self.x.closes[self.closes_seen].clone();
            let resend = self.press.as_ref().is_some_and(|p| p.during) || self.again.contains(&tag) || beside.iter().any(|t| self.again.contains(t));
            self.closes_seen += 1;
            let confirmed = self.press.as_ref().is_some_and(|p| self.said[p.toasts.min(self.said.len())..].iter().any(|t| t.contains("a second close was sent")));
            self.hit("closes that reached the exchange");
            if waiting + volume > net.abs() { self.bad_close(if confirmed { "double, asked for by a second press" } else { "DOUBLE closes on their way for more than is open" }, format!("{volume} beside {waiting} with {net} open"), resend, &tag) }
            if self.auto { continue }
            match self.press.as_mut() {
                None => self.bad("executed: a close nobody pressed for", format!("{volume} of life {life}")),
                Some(p) => {
                    p.closed += volume;
                    p.owed = (p.owed - volume).max(0);
                    let p = p.clone();
                    let own = p.on_way.get(&self.x.opened_by).copied();
                    if let Some(own) = own { if p.closed > own.max(p.net.abs() + p.more) { self.bad_close("EXECUTED more than was open or on its way at the press", format!("{} with {} open and {} on its way", p.closed, p.net, p.more), resend, &tag) } }
                    else if p.life != life || p.net == 0 { self.bad_close("EXECUTED another position closed", format!("{volume} of life {life}, pressed for life {} with {}", p.life, p.net), resend, &tag) }
                    else if p.closed + p.pending > p.net.abs() + p.more { self.bad_close("EXECUTED more than was open or on its way at the press", format!("{} and {} from before, {} open at the press", p.closed, p.pending, p.net), resend, &tag) }
                }
            }
        }
        // Deals that no close made take off what the press still has to close.
        while self.deals_seen < self.x.deals.len() {
            let line = &self.x.deals[self.deals_seen].line;
            let v: i64 = line["volume"].as_str().unwrap().parse().unwrap();
            let signed = if line["side"] == "buy" { v } else { -v };
            self.deals_seen += 1;
            if let Some(p) = self.press.as_mut() && signed.signum() == -p.net.signum() && p.pending + p.closed < p.net.abs() { p.owed = p.owed.min(self.x.pos.net.abs()) }
        }
        if let Some(p) = self.press.as_mut() {
            if self.x.pos.life != p.life || self.x.pos.net == 0 { p.owed = 0 }
            let left = self.x.pos.net.abs() - self.x.queue.iter().filter(|o| o.close).map(|o| o.left.abs()).sum::<i64>();
            p.owed = p.owed.min(left.max(0));
        }
        if std::mem::take(&mut self.x.crossed) > 0 { self.bad("a close filled against nothing (race)", format!("{:?}", self.x.log.last())) }
    }
    fn poll(&mut self) {
        self.x.now = self.now;
        let notices = self.a.poll_broker(self.now);
        for n in notices { if self.trace { self.story.push(format!("{} notice: {n}", self.now - T0)) } self.said.push(format!("notice: {n}")) }
        // A refusal and a fill in one read: the one toast slot keeps the last.
        self.look_refused();
        self.drain(false);
        self.look();
    }
    fn answer(&mut self) { self.x.now = self.now; if self.x.linked { self.x.accept() } self.judge(); self.poll(); }
    fn states(&mut self, n: usize) {
        for _ in 0..n {
            for _ in 0..3 { self.now += BEAT / 4; self.poll(); }
            self.now += BEAT / 4;
            self.x.now = self.now;
            if self.x.linked { self.x.accept() }
            let still = self.x.queue.iter().all(|o| o.kind != "market") && self.x.late.is_empty() && self.x.linked && !self.x.logged_out && !self.x.other && self.x.inbox.is_empty();
            let refused = self.x.refused.len();
            self.x.state();
            self.judge();
            let said = self.said.len();
            self.poll();
            let _ = refused;
            if self.x.refused.len() > self.told_refused && self.x.inbox.is_empty() {
                if !self.waits() && !self.said[said..].iter().any(|t| t.contains("refused") || t.contains("NOT")) { self.replaced = Some(self.said[said..].last().cloned().unwrap_or_default()) }
                self.told_refused = self.x.refused.len();
            }
            let settled = still && self.x.all_told() && self.x.last_deal + self.x.list_late + 1 < self.x.states;
            self.clean = if settled && self.x.wrong > 0 && self.x.pos.net != 0 { self.clean + 1 } else { 0 };
            self.right_clean = if settled && self.x.wrong == 0 { self.right_clean + 1 } else { 0 };
            if self.waits() { self.hit("states with an exit that waits") } else if self.x.inbox.is_empty() { self.flat_takes = self.flat_takes && !self.x.queue.iter().all(|o| o.kind == "market") && self.clean == 0 && self.right_clean < 2 }
            if self.shown() != 0 || self.proven() { self.missing_from = None } else if self.missing_from.is_none() { self.missing_from = Some(self.said.len()) }
            if self.right_clean >= 5 && self.x.pos.net == 0 && self.waits() { self.bad("waits on after a real close", format!("{} settled states", self.right_clean)) }
            if NEW { self.promises() }
        }
    }
    /// The promises that hold at every state of a list that wrongly shows nothing.
    fn promises(&mut self) {
        let panel = unlisted_on_panel(&self.a);
        if self.waits() && self.clean > 0 { self.hit("states with an exit that waits for the list") }
        if self.waits() && self.clean >= 4 && !panel { self.bad(if self.clean >= 8 { "P3 not told in 8 states" } else { "P3 late: not told in 4 states" }, format!("list empty for {} settled states", self.clean)) }
        if panel {
            self.hit("states with the panel's word");
            if self.shown() != 0 { self.bad("P3 the panel says so beside a listed position", String::new()) }
            let from = self.press.as_ref().map_or(0, |p| p.toasts);
            if self.clean >= 4 && !self.said[from.min(self.said.len())..].iter().any(|t| t.contains("the exit still waits")) { self.bad("P3 on the panel and in no toast since the press", String::new()) }
        }
        // 5: under the lock each exit that stays is named.
        if self.locked && self.clean >= 7 && !self.waits() && !self.proven() && self.shown() == 0 && self.x.wrong == 1 && let Some(from) = self.missing_from {
            let rests: Vec<(OrderId, String)> = self.a.working_orders().iter().filter(|o| self.ids.get(&o.id).is_some_and(|t| self.exits.contains(t) && self.x.queue.iter().any(|q| &q.tag == t))).map(|o| (o.id, format!("{} {} @", if o.side == Side::Buy { "buy" } else { "sell" }, o.quantity.normalize()))).collect();
            for (id, name) in rests {
                let number = self.a.venue_ref(BracketTarget::Order(id)).unwrap_or(id.0);
                let named = self.said[from.min(self.said.len())..].iter().filter(|t| t.contains("stays, as it may be your protection") && t.contains(&format!("#{number} ")) && t.contains("check the position in the terminal")).count();
                self.hit("exits looked for in a toast");
                if named == 0 { self.bad("P5 an exit that stays is not named", format!("{name} after {} settled states", self.clean)) }
                if named > 1 { self.bad("P5 named again and again", format!("{name} {named} times")) }
            }
        }
    }
    fn hand<X>(&mut self, act: impl FnOnce(&mut PaperAccount) -> X) -> X { self.drain(false); let out = act(&mut self.a); self.drain(true); out }
    fn place(&mut self, i: OrderIntent) -> bool {
        let (from, shown, signed) = (self.sent.len(), self.shown(), i.quantity.to_i64().unwrap() * if i.side == Side::Buy { 1 } else { -1 });
        let placed = self.hand(|a| a.try_place_intent(i)).unwrap_or_default();
        let went = self.sent[from..].iter().any(|s| s.starts_with("submit"));
        if went {
            let tag = self.x.inbox.back().unwrap()["id"].as_str().unwrap().to_owned();
            if let Some(id) = placed.iter().find_map(|e| if let VenueEvent::Placed(o) = e { Some(o.id) } else { None }) { self.ids.insert(id, tag.clone()); }
            if signed.signum() == -shown.signum() && signed.abs() <= shown.abs() { self.exits.insert(tag); }
            self.hit("orders placed");
        }
        went
    }
    fn press(&mut self, how: u8, part: i64) {
        self.judge();
        let pos = self.x.pos;
        let queued: i64 = self.x.queue.iter().filter(|o| o.close).map(|o| o.left.abs()).sum();
        // One not there yet counts once it reaches the exchange.
        let pending = queued.min(pos.net.abs());
        let all = how != 6;
        let (panel, toasts, from) = (NEW && unlisted_on_panel(&self.a) && self.clean >= 1 && self.x.inbox.is_empty(), self.said.len(), self.sent.len());
        // Which orders a flatten can cancel at once: known, and no cancel sent yet.
        let ready = self.a.broker().is_some_and(|b| b.account().is_some() && b.is_read()) && self.x.linked && !self.x.logged_out && !self.x.other;
        let resting: Vec<u64> = self.a.working_orders().iter().filter_map(|o| self.a.venue_ref(BracketTarget::Order(o.id))).filter(|t| !self.sent.iter().any(|s| s == &format!("cancel  order #{t}") || s == &format!("cancel order #{t}"))).collect();
        // What the app may count in: its own orders on their way, on the position's side.
        let on_way = |tag: &str| self.ids.values().any(|t| t == tag);
        let more: i64 = self.x.queue.iter().filter(|o| !o.close && on_way(&o.tag) && o.left.signum() == pos.net.signum()).map(|o| o.left.abs()).sum::<i64>()
            + self.x.inbox.iter().filter(|r| r["type"] == "submit" && (r["side"] == "buy") == (pos.net > 0)).map(|r| r["volume"].as_str().unwrap().parse::<i64>().unwrap_or(0)).sum::<i64>()
            + self.x.late.iter().filter(|l| !l.2 && l.1.signum() == pos.net.signum()).map(|l| l.1.abs()).sum::<i64>();
        let shown_life = (self.shown() != 0).then(|| self.x.listed.map(|p| p.life)).flatten();
        let unknown = (pos.net.abs() - self.x.told_net().abs()).max(0);
        self.clean = 0;
        self.look();
        let during = self.resend_open();
        let beside = self.x.inbox.iter().any(|r| r["type"] == "close") || queued > 0;
        let stale = !self.x.all_told();
        self.presses += 1;
        // Own orders the app knew to be on their way, with what of them was not told yet.
        let volume = |v: &Value| v.as_str().and_then(|v| v.parse::<Decimal>().ok()).and_then(|v| v.to_i64()).unwrap_or(0);
        let mut on_way = BTreeMap::<String, i64>::new();
        for o in self.x.queue.iter().filter(|o| !o.close && !o.tag.is_empty()) { *on_way.entry(o.tag.clone()).or_default() += o.left.abs() }
        for r in self.x.inbox.iter().filter(|r| r["type"] == "submit") { *on_way.entry(r["id"].as_str().unwrap().to_owned()).or_default() += volume(&r["volume"]) }
        for l in self.x.late.iter().filter(|l| !l.2) { *on_way.entry(l.3.clone()).or_default() += l.1.abs() }
        for x in &self.x.deals[self.x.deals_sent..] { let tag = x.line["comment"].as_str().unwrap(); if !tag.is_empty() && x.line["entry"] != "out" && !self.under.contains_key(tag) { *on_way.entry(tag.to_owned()).or_default() += volume(&x.line["volume"]) } }
        let untold = pos.net != 0 && self.x.opened_deal >= self.x.deals_sent && self.x.deals.len() > self.x.opened_deal;
        if during { self.hit("presses while the app sends an earlier one again") }
        let (at, no) = (self.now, self.presses);
        self.replaced = None;
        self.press = Some(Press { shown_life, more, unknown, all, net: pos.net, life: pos.life, pending, closed: 0, owed: if all { pos.net.abs() } else { part.min(pos.net.abs()) }, toasts, lock: how == 8, ended_well: false, at, no, during, on_way, untold, stale, beside, asked: self.asked.len() });
        let events = match how {
            5 => self.hand(|a| a.close_position()),
            6 => self.hand(|a| a.close_half(d(part))),
            7 => { self.flat_takes = true; self.hand(|a| a.flatten_by_hand()) }
            _ => { self.flat_takes = true; self.hand(|a| a.flatten()) }
        };
        for e in &events { if let VenueEvent::Notice(n) = e { self.said.push(format!("notice: {n}")) } if let VenueEvent::Rejected(r) = e { self.said.push(format!("refused: {r}")) } }
        if self.waits() || self.sent[from..].iter().any(|s| s.starts_with("close")) { self.owner = self.presses }
        self.hit(match how { 5 => "presses of Close", 6 => "presses of Close part", 7 => "flattens by hand", _ => "flattens of the lock" });
        if self.x.wrong > 0 && pos.net != 0 { self.hit("presses during a wrong list") }
        if how >= 7 && ready {
            for t in resting { if !self.sent[from..].iter().any(|s| s.starts_with("cancel") && s.ends_with(&format!("#{t}"))) { self.bad("P1 a flatten that left a cancel out", format!("order #{t}")) } }
        }
        if panel && how != 6 && self.shown() == 0 {
            self.hit("presses repeated while told");
            if !self.said[toasts..].iter().any(|t| t.contains("the exit still waits")) { self.bad("P3 a repeated press is not answered", format!("{:?}", &self.said[toasts..])) }
        }
    }
    fn step(&mut self, o: Op) {
        let (a, b) = (o.1, o.2);
        if self.trace { self.story.push(format!("--- {}", words(&vec![o]))) }
        let (net, shown) = (self.x.pos.net, self.shown());
        match o.0 {
            1 | 2 if shown != 0 => { let (h, q) = (shown.signum(), a.min(shown.abs())); let i = if o.0 == 1 { OrderIntent::stop(side(-h), d(q), d(10_000 - 50 * h)) } else { OrderIntent::limit(side(-h), d(q), d(10_000 + 50 * h)) }; self.place(i); }
            3 => { self.place(OrderIntent::market(side(a), d(a.abs()))); }
            4 => { self.place(OrderIntent::limit(side(a), d(a.abs()), d(10_000 - 30 * a.signum()))); }
            5..=8 => self.press(o.0, a),
            9 => self.states(a as usize),
            10 => self.x.wrong = a as u8,
            11 => self.x.list_late = a as usize,
            12 => self.x.deal_late = a as usize,
            13 if !self.x.queue.is_empty() => { let at = a as usize % self.x.queue.len(); self.x.fill(at, b) }
            14 => self.x.fill_market(),
            15 if net != 0 => self.x.outside(-net.signum() * a.min(net.abs()), "client", if b == 1 { MAGIC } else { 0 }),
            16 => { let s = if net == 0 { a.signum() } else { net.signum() }; self.x.outside(s * a.abs(), "client", if b == 1 || net == 0 { MAGIC } else { 0 }) }
            29 => { let s = if net == 0 { a.signum() } else { net.signum() }; self.x.part(s * a.abs(), b == 1) }
            17 if net != 0 => self.x.outside(-2 * net, "client", MAGIC),
            18 if net != 0 => self.x.outside(-net, "sl", MAGIC),
            19 => {
                self.x.bridge.disconnect(); self.x.linked = false;
                for _ in 0..a / 500 { self.now += 500; self.poll(); }
                let i = self.x.new_session(b == 1); self.x.bridge.connect(&i); self.poll(); self.clean = 0; self.right_clean = 0;
            }
            20 => { self.x.logged_out = true; self.states(a as usize); self.x.logged_out = false; self.clean = 0 }
            21 => { self.x.other = true; self.states(a as usize); self.x.other = false; self.clean = 0 }
            22 => {
                self.judge();
                self.run += 1;
                let (acc, bridge) = app(&self.dir, &self.lock, self.run);
                self.a = acc; self.x.bridge = bridge;
                let i = self.x.new_session(b == 1); self.x.bridge.connect(&i);
                if self.press.as_ref().is_some_and(|p| p.owed > 0) { self.hit("restarts with a press not carried out") }
                // What the app forgot is not judged: its closes on their way count on.
                if let Some(p) = self.press.as_mut() { p.owed = 0; p.ended_well = true }
                self.exits.clear(); self.ids.clear(); self.resends = false; self.again.clear(); self.refused_seen = self.x.refused.len(); self.told_refused = self.x.refused.len(); self.flat_takes = false; self.missing_from = None; self.clean = 0;
                self.poll();
            }
            23 => { if let Some(r) = self.a.broker().map(|b| b.reconcile().revision) { let now = self.now; let _ = self.a.ack_reconcile(r, now); self.drain(true) } }
            24 if !self.a.working_orders().is_empty() => {
                let at = a as usize % self.a.working_orders().len();
                let id = self.a.working_orders()[at].id;
                let ticket = self.a.venue_ref(BracketTarget::Order(id));
                let tag = ticket.and_then(|t| self.x.queue.iter().find(|o| o.ticket == t)).map(|o| o.tag.clone()).or_else(|| self.ids.get(&id).cloned());
                if let Some(tag) = tag { self.hand_cancelled.insert(tag); }
                let (from, again) = (self.sent.len(), ticket.is_some_and(|t| self.sent.iter().any(|s| s.starts_with("cancel") && s.ends_with(&format!("#{t}")))));
                let ready = self.a.broker().is_some_and(|b| b.account().is_some()) && self.x.linked && !self.x.logged_out && !self.x.other;
                self.hand(|a| a.cancel_order(id));
                if ready && !again && ticket.is_some() && !self.sent[from..].iter().any(|s| s.starts_with("cancel")) { self.bad("P5 a cancel by hand did not go", String::new()) }
            }
            25 => self.x.blind = a as usize,
            26 => self.answer(),
            27 => { let _ = self.lock.lock_now(self.a.lock_at()); self.locked = true; self.clean = 0 }
            28 => self.x.answers.push_back(a),
            31 => { let at = self.a.lock_at(); self.lock.record_close(at, &lost(1_200)); self.auto = true; self.locked = true; self.clean = 0 }
            _ => {}
        }
        self.judge();
        self.drain(false);
    }
    /// A wait that outlasts a real close: one acknowledgement ends it, that is said, and entries go.
    fn one_ack(&mut self) {
        if !(NEW && self.x.pos.net == 0 && self.right_clean >= 5 && self.waits()) { return }
        self.hit("waits that outlast a real close");
        if !unlisted_on_panel(&self.a) { self.bad("M3 a wait outlasts a real close and is not told", format!("{:?}", self.a.entry_block())); return }
        if self.a.entry_block().is_none() { self.bad("M3 entries go beside a told wait", String::new()) }
        let from = self.said.len();
        self.step(Op(23, 0, 0));
        self.states(1);
        if self.waits() || unlisted_on_panel(&self.a) { self.bad("M3 one acknowledgement does not end the wait", String::new()) }
        if !self.said[from..].iter().any(|t| t.contains("was NOT")) { self.bad("M3 the end of the wait is not said", format!("{:?}", &self.said[from..])) }
        self.states(1);
        if let Some(why) = self.a.entry_block() { self.bad("M3 entries still wait after the acknowledgement", why.to_owned()) }
        else if !self.locked && !self.auto {
            let sent = self.sent.len();
            if !self.place(OrderIntent::limit(Side::Buy, d(1), d(9_000))) { self.bad("M3 an entry did not go after the acknowledgement", format!("{:?}", &self.said[from..])); return }
            self.states(2);
            if let Some(id) = self.a.working_orders().iter().find(|o| o.side == Side::Buy && o.quantity == d(1)).map(|o| o.id) { self.hand(|a| a.cancel_order(id)); self.states(2); }
            if self.sent[sent..].iter().any(|s| s.starts_with("close")) { self.bad("M3 a close went after the acknowledgement", String::new()) }
            self.hit("waits ended by one acknowledgement, an entry went");
        }
        self.hit("waits ended by one acknowledgement");
    }
    fn end(&mut self, promised: bool) {
        if self.trace { self.story.push("--- all right again".into()) }
        self.x.wrong = 0; self.x.blind = 0; self.x.list_late = 0; self.x.deal_late = 0; self.x.answers.clear();
        for _ in 0..9 { self.states(1); self.x.fill_market(); self.judge(); }
        if let Some(p) = self.press.clone() && !self.auto && p.owed > 0 && self.x.pos.life == p.life && self.x.pos.net.signum() == p.net.signum() {
            let mut since: Vec<String> = self.said[p.toasts.min(self.said.len())..].to_vec(); since.extend(on_panel(&self.a, false));
            let word = since.iter().any(|t| WORD.iter().any(|w| t.contains(w)) && !t.contains("the exit still waits") && !t.contains("stays, as it may"));
            let still = since.iter().any(|t| t.contains("the exit still waits"));
            self.bad(if word { "left open, and said" } else if p.shown_life.is_some_and(|l| l != p.life) { "left open without a word: the one on screen at the press closed, this is a later one" } else if p.untold { "left open without a word: opened before the press and not told yet" } else if p.owed <= p.unknown { "left open without a word: what was added before the press and not told yet" } else if self.waits() { "left open, the exit waits still" } else if self.replaced.is_some() { "LOST a close, the refusal said under a newer toast" } else if still { "LOST a close, said to wait and its end not said" } else if p.closed > 0 { "LOST a part of a close without a word" } else { "LOST a close without a word" }, format!("{} of {} not closed, pressed all {} by the lock {}, told that it waits {still}; {since:?}", p.owed, p.net, p.all, p.lock));
        }
        if self.auto && self.x.pos.net != 0 { self.bad("left open after the day's loss", format!("{}", self.x.pos.net)) }
        self.one_ack();
        for _ in 0..3 { self.step(Op(23, 0, 0)); self.states(2); self.x.fill_market(); }
        let before = self.sent.len();
        let net = self.x.pos.net;
        self.x.outside(-net, "client", 0);
        self.press = None;
        self.states(14);
        self.x.fill_market();
        self.one_ack();
        if let Some(why) = self.a.entry_block() { self.bad("entries wait for an acknowledgement after a real close", why.to_owned()) }
        for _ in 0..2 { self.step(Op(23, 0, 0)); self.states(2); }
        if self.waits() { let why = format!("position proven {} shown {}", self.proven(), self.shown()); self.bad("P4 the exit waits for ever", why) }
        if NEW && unlisted_on_panel(&self.a) { self.bad("P4 the panel's word stays for ever", String::new()) }
        if let Some(why) = self.a.entry_block() { self.bad("BLOCKED entries for ever", why.to_owned()) }
        if self.sent[before..].iter().any(|s| s.starts_with("close") || s.starts_with("submit")) { self.bad("P4 something sent after the end", format!("{:?}", &self.sent[before..])) }
        // A later position is nobody's to close.
        if self.x.pos.net == 0 && !self.locked && self.a.entry_block().is_none() {
            let from = self.sent.len();
            self.place(OrderIntent::market(Side::Buy, d(2)));
            for _ in 0..2 { self.states(1); self.x.fill_market(); }
            self.states(6);
            if self.sent[from..].iter().any(|s| s.starts_with("close")) { self.bad("OTHER the wait closed a position opened long after it", String::new()) }
            if self.x.pos.net != 2 { self.bad("a later entry did not go or did not stay", format!("{}", self.x.pos.net)) }
            if self.waits() { self.bad("P4 the exit waits beside a later position", String::new()) }
        }
        if self.shown() != self.x.pos.net { self.bad("SHOWN wrong at the end", format!("{} of {}", self.shown(), self.x.pos.net)) }
    }
}

struct Verdict { kinds: BTreeMap<String, String>, hash: u64, story: Vec<String>, count: BTreeMap<&'static str, usize>, log: String, sent: String, asked: Vec<(i64, u64, bool)>, marks: BTreeMap<String, (usize, Option<(i64, u64)>)> }
fn run(s: &Script, trace: bool) -> Verdict {
    let made = std::panic::catch_unwind(|| {
        let dir = ScratchDir::new("s10d");
        let first = s[0];
        let mut t = S::start(dir.path(), first.1, first.2 == 1, trace);
        for o in &s[1..] { t.step(*o) }
        t.end(true);
        Verdict { hash: t.hash.finish(), kinds: std::mem::take(&mut t.kinds), story: std::mem::take(&mut t.story), count: std::mem::take(&mut t.count), log: t.x.log.join(", "), sent: t.sent.join(", "), asked: std::mem::take(&mut t.asked), marks: std::mem::take(&mut t.marks) }
    });
    made.unwrap_or_else(|e| {
        let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned())).unwrap_or_default();
        Verdict { kinds: BTreeMap::from([("PANIC".to_owned(), why)]), hash: 0, story: vec![], count: BTreeMap::new(), log: String::new(), sent: String::new(), asked: vec![], marks: BTreeMap::new() }
    })
}

// ---------------------------------------------------------------- the other tree

/// Answers scripts on stdin, for the test of the other tree.
#[test]
fn serve() {
    if std::env::var("SERVE").is_err() { return }
    std::panic::set_hook(Box::new(|_| {}));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (trace, script) = line.strip_prefix('T').map_or((false, line.as_str()), |s| (true, s));
        let v = run(&parse(script), trace);
        if trace { println!("@@S {}", v.story.join(" ## ")); }
        println!("@@H {}", v.asked.iter().map(|(t, h, _)| format!("{t}:{h}")).collect::<Vec<_>>().join(","));
        println!("@@V {}|{}", v.hash, v.kinds.iter().map(|(k, w)| format!("{k}={}", w.replace(['|', '\n'], "/"))).collect::<Vec<_>>().join("|"));
    }
}
struct Old { asked: Vec<(i64, u64)>, child: std::process::Child, out: BufReader<std::process::ChildStdout> }
impl Old {
    fn new() -> Self {
        let mut child = std::process::Command::new(std::env::var("OLD_BIN").expect("OLD_BIN")).args(["serve", "--exact", "--nocapture", "--test-threads=1"]).env("SERVE", "1")
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Self { asked: vec![], child, out }
    }
    fn ask(&mut self, s: &Script, trace: bool) -> (u64, BTreeMap<String, String>, Vec<String>) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{}{}", if trace { "T" } else { "" }, text(s)).unwrap();
        let mut story = vec![];
        loop {
            let mut line = String::new();
            assert!(self.out.read_line(&mut line).unwrap() > 0, "the other tree died on {}", text(s));
            if let Some(at) = line.find("@@S ") { story = line[at + 4..].trim_end().split(" ## ").map(str::to_owned).collect() }
            if let Some(at) = line.find("@@H ") { self.asked = line[at + 4..].trim_end().split(',').filter_map(|p| p.split_once(':')).map(|(t, h)| (t.parse().unwrap(), h.parse().unwrap())).collect() }
            if let Some(at) = line.find("@@V ") {
                let mut parts = line[at + 4..].trim_end().split('|');
                let hash = parts.next().unwrap().parse().unwrap();
                return (hash, parts.filter_map(|p| p.split_once('=')).map(|(k, w)| (k.to_owned(), w.to_owned())).collect(), story);
            }
        }
    }
}
impl Drop for Old { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

/// The kind without where it came from.
fn bare(k: &str) -> &str { k.split(" ~").next().unwrap() }
fn has_kind(o: &BTreeMap<String, String>, k: &str) -> bool { if k.starts_with("LOST") { return silent(o) } o.keys().any(|x| bare(x) == bare(k)) }
/// The kinds of `v`, with where a judged close came from:
/// `i`: an app resend or a press during one; `i repeat`: it repeats a close of the same press that main sent alike.
/// `ii resend first`: an ordinary press after the trees had parted by an app resend; `ii other first`: by something else.
/// `iii`: an ordinary press, and the trees had not parted before it.
fn sorted_kinds(v: &Verdict, old: &[(i64, u64)], o: &BTreeMap<String, String>) -> Vec<String> {
    let at = v.asked.iter().zip(old).position(|(a, b)| (a.0, a.1) != *b).unwrap_or(v.asked.len().min(old.len()));
    let resend = v.asked.get(at).is_some_and(|x| x.2);
    let mut out: Vec<String> = v.kinds.keys().map(|k| { let (press, root) = v.marks.get(k).copied().unwrap_or_default();
        if k.ends_with("~ii") { if at >= press { format!("{k}i") } else if resend { format!("{k} resend first") } else { format!("{k} other first") } }
        else if k.contains(" ~i ") && root.is_some_and(|r| old.contains(&r)) { format!("{} ~i repeats a close main sent alike", bare(k)) }
        else if k.starts_with("LOST") { format!("{k} ~{}", if silent(o) { "main loses it too" } else if o.contains_key("left open, and said") { "main tells" } else { "main closes" }) }
        else { k.clone() } }).collect();
    out.sort(); out.dedup(); out
}
fn silent(o: &BTreeMap<String, String>) -> bool { o.keys().any(|k| k.starts_with("LOST") || k.starts_with("left open without a word")) }
const REQUESTS: &str = "DIFFERENT requests";
/// The shortest script that still shows it: steps left out, then numbers made smaller.
fn cut(mut s: Script, mut left: i32, holds: &mut dyn FnMut(&Script) -> bool) -> Script {
    loop {
        let mut better = false;
        let mut size = (s.len() / 2).max(1);
        while size > 0 {
            let mut at = 1;
            while at < s.len() && left > 0 {
                let mut t = s.clone();
                t.drain(at..(at + size).min(s.len()));
                left -= 1;
                if holds(&t) { s = t; better = true } else { at += size }
            }
            size /= 2;
        }
        for at in 0..s.len() {
            for (a, b) in [(1, s[at].2), (0, s[at].2), (s[at].1 / 2, s[at].2), (s[at].1 - s[at].1.signum(), s[at].2), (s[at].1, 0)] {
                if left == 0 || (a, b) == (s[at].1, s[at].2) || (a.abs(), b) > (s[at].1.abs(), s[at].2) { continue }
                if a == 0 && !matches!(s[at].0, 10 | 11 | 12 | 13 | 24 | 28) { continue }
                let mut t = s.clone();
                t[at] = Op(s[at].0, a, b);
                left -= 1;
                if holds(&t) { s = t; better = true }
            }
        }
        if !better || left == 0 { return s }
    }
}

// ---------------------------------------------------------------- the sessions

struct R(u64);
impl R {
    fn n(&mut self, k: u64) -> i64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; ((self.0 >> 11) % k) as i64 }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Right, Wrong, Late, Any, First, Locked, LockedLate }
/// `Right`: lists and deals always right and in time. `Wrong`: an empty list for any time, or a bridge that finds nothing.
/// `Late`: that, and lists and deals up to 4 states late. `Any`: up to 12 late.
fn draw(seed: u64, mode: Mode) -> Script {
    let mut r = R(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..5 { r.n(2); }
    let sign = |r: &mut R| if r.n(2) == 0 { 1 } else { -1 };
    let h = sign(&mut r);
    let mut s = vec![Op(0, h * if r.n(8) == 0 { 0 } else { 1 + r.n(4) }, i64::from(r.n(6) == 0))];
    if r.n(3) > 0 { s.push(Op(1, 1 + r.n(4), 0)); s.push(Op(26, 0, 0)); s.push(Op(9, 1 + r.n(2), 0)); }
    let most = if mode == Mode::Any { 13 } else { 5 };
    // Most sessions have no broken link, login or answer: what they show is the rule itself.
    let rough = r.n(3) == 0;
    if matches!(mode, Mode::Locked | Mode::LockedLate) { return locked(&mut r, s, mode == Mode::LockedLate) }
    if mode == Mode::First {
        // The first list after a start is wrong, in a third of them more than one.
        s.extend([Op(22, 0, r.n(2)), Op(10, 1, 0), Op(9, [1, 1, 1, 2, 3, 6][r.n(6) as usize], 0), Op(10, 0, 0), Op(9, 1 + r.n(6), 0)]);
        if r.n(2) == 0 { s.push(Op(23, 0, 0)) }
        if r.n(2) == 0 { s.extend([Op(1, 1 + r.n(4), 0), Op(26, 0, 0), Op(9, 1, 0)]) }
    }
    for _ in 0..(4 + r.n(18)) {
        let o = match r.n(40) {
            0 => Op(1, 1 + r.n(4), 0), 1 => Op(2, 1 + r.n(4), 0), 2 => Op(3, sign(&mut r) * (1 + r.n(3)), 0), 3 => Op(4, sign(&mut r) * (1 + r.n(3)), 0),
            4 | 5 => Op(5, 0, 0), 6 | 7 => Op(6, 1 + r.n(2), 0), 8..=10 => Op(7, 0, 0), 11 | 12 => Op(8, 0, 0),
            13..=16 => Op(9, [1, 1, 2, 3, 4, 6][r.n(6) as usize], 0),
            17..=21 if mode != Mode::Right => { let long = [1, 2, 3, 4, 6, 40][r.n(6) as usize]; s.push(Op(10, 1 + i64::from(r.n(5) == 0), 0)); if r.n(3) > 0 { s.push(Op(9, long, 0)) } if r.n(3) == 0 { Op(10, 0, 0) } else { Op(9, 1, 0) } }
            22 | 23 if mode != Mode::Right => Op(10, 0, 0),
            24 if mode != Mode::Right => Op(25, 1 + r.n(4), 0),
            25 if matches!(mode, Mode::Late | Mode::Any | Mode::First) => Op(11, r.n(most), 0),
            26 | 27 if matches!(mode, Mode::Late | Mode::Any | Mode::First) => Op(12, r.n(most), 0),
            28 => Op(13, r.n(3), 1 + r.n(3)), 29 | 30 => Op(14, 0, 0), 31 => Op(15, 1 + r.n(4), r.n(2)), 32 => Op(16, sign(&mut r) * (1 + r.n(2)), r.n(2)),
            33 => if r.n(2) == 0 { Op(17, 0, 0) } else { Op(18, 0, 0) },
            34 => if r.n(2) == 0 { Op(23, 0, 0) } else { Op(24, r.n(3), 0) },
            35 => if r.n(4) == 0 && s[0].2 == 1 { Op(31, 0, 0) } else { Op(27, 0, 0) },
            36 | 37 if rough => match r.n(5) { 0 | 1 => Op(19, 500 * (1 + r.n(20)), r.n(2)), 2 => Op(20, 1 + r.n(4), 0), 3 => Op(21, 1 + r.n(3), 0), _ => Op(22, 0, r.n(2)) },
            38 if rough => Op(28, r.n(4), 0),
            39 => Op(26, 0, 0),
            _ => Op(9, 1, 0),
        };
        s.push(o);
        if matches!(o.0, 5..=8 | 1..=4) && r.n(3) > 0 { s.push(Op(26, 0, 0)); if r.n(2) == 0 { s.push(Op(14, 0, 0)) } }
    }
    s
}
/// Exits under a lock: positions opened at the terminal, in parts, seen first by a wrong list, and hardly a press.
fn locked(r: &mut R, mut s: Script, late: bool) -> Script {
    let sign = |r: &mut R| if r.n(2) == 0 { 1 } else { -1 };
    if r.n(2) == 0 { s[0] = Op(0, 0, 0) } else { s[0].2 = 0 }
    let mut day = false;
    for _ in 0..(6 + r.n(16)) {
        let o = match r.n(30) {
            0..=4 => { s.push(Op(1 + r.n(2) as u8, 1 + r.n(3), 0)); s.push(Op(26, 0, 0)); Op(9, 1, 0) }
            5 | 6 => Op(29, sign(r) * (1 + r.n(2)), 1), 7 | 8 => Op(29, sign(r) * (1 + r.n(2)), 0), 9 => Op(16, sign(r) * (1 + r.n(2)), r.n(2)),
            10 | 11 => Op(15, 1 + r.n(3), r.n(2)), 12 => if r.n(2) == 0 { Op(18, 0, 0) } else { Op(17, 0, 0) },
            13 => { s.push(Op(4, sign(r) * (1 + r.n(3)), 0)); Op(26, 0, 0) }
            14 | 15 => Op(13, r.n(3), 1 + r.n(2)),
            16 | 17 => { s.extend([Op(10, 1, 0), Op(9, [1, 2, 3, 6, 12][r.n(5) as usize], 0)]); Op(10, 0, 0) }
            18 => Op(10, i64::from(r.n(2) == 0), 0),
            19 | 20 => { s.push(Op(10, 1, 0)); s.push(match r.n(4) { 0 | 1 => Op(22, 0, r.n(2)), 2 => Op(20, 1 + r.n(2), 0), _ => Op(19, 500 * (1 + r.n(16)), r.n(2)) }); s.push(Op(9, 1 + r.n(3), 0)); Op(10, 0, 0) }
            21 if late => Op(11, r.n(5), 0), 22 | 23 if late => Op(12, r.n(5), 0),
            24 | 25 => Op(23, 0, 0),
            26 if !day => { day = true; Op(27, 0, 0) }
            27 => match r.n(4) { 0 => Op(5, 0, 0), 1 => Op(6, 1, 0), 2 => Op(24, r.n(3), 0), _ => Op(14, 0, 0) },
            _ => Op(9, 1 + r.n(4), 0),
        };
        s.push(o);
    }
    if !day { let at = 1 + r.n(s.len() as u64) as usize; s.insert(at, Op(27, 0, 0)) }
    s
}
/// A failure of the change itself, or of a promise it makes.
fn matters(k: &str) -> bool { !k.starts_with(char::is_lowercase) }

fn compare(name: &str, scripts: impl Iterator<Item = (String, Script)>, right: bool) {
    std::panic::set_hook(Box::new(|_| {}));
    let mut old = Old::new();
    let mut count = BTreeMap::<&'static str, usize>::new();
    let (mut both, mut only_new, mut only_old) = (BTreeMap::<String, usize>::new(), BTreeMap::<String, usize>::new(), BTreeMap::<String, usize>::new());
    let mut shown = BTreeMap::<(String, bool), usize>::new();
    let mut texts = BTreeSet::new();
    let (mut n, mut same) = (0usize, 0usize);
    for (label, s) in scripts {
        n += 1;
        let v = run(&s, false);
        for (k, c) in &v.count { *count.entry(k).or_default() += c }
        let (hash, o, _) = old.ask(&s, false);
        same += usize::from(hash == v.hash);
        let mut kinds: Vec<String> = sorted_kinds(&v, &old.asked, &o);
        let _ = right;
        if hash != v.hash { kinds.push(REQUESTS.to_owned()) }
        for k in o.keys().filter(|k| !has_kind(&v.kinds, k)) { *only_old.entry(k.clone()).or_default() += 1 }
        for k in kinds {
            let has = has_kind(&o, &k);
            *(if has { &mut both } else { &mut only_new }).entry(k.clone()).or_default() += 1;
            let c = shown.entry((k.clone(), has)).or_default();
            *c += 1;
            if *c > if has { 1 } else if k.contains("~ii ") { 3 } else if matters(&k) { 8 } else { 2 } { continue }
            let mut holds = |t: &Script| {
                let v = run(t, false);
                if k == REQUESTS || k.starts_with("different") { return old.ask(t, false).0 != v.hash }
                let (_, o, _) = old.ask(t, false);
                sorted_kinds(&v, &old.asked, &o).contains(&k) && has_kind(&o, &k) == has
            };
            let small = cut(s.clone(), if has { 80 } else { 400 }, &mut holds);
            if !texts.insert((k.clone(), has, words(&small).replace('-', ""))) { continue }
            let v = run(&small, true);
            let (_, o, story) = old.ask(&small, true);
            println!("EXAMPLE {name} {label} {} {k}\n   short: {}\n   script: {}\n   why: {:?}\n   exchange: {}\n   main says: {o:?}", if has { "MAIN TOO" } else { "ONLY HERE" }, words(&small), text(&small), v.kinds.iter().find(|(x, _)| bare(x) == bare(&k)).map(|(_, w)| w), v.log);
            println!("   story: {}\n   story on main: {}", v.story.join("\n      "), story.join("\n      "));
        }
    }
    println!("SESSIONS {name}: {n}, same requests as main in {same}");
    for (k, c) in &count { println!("COUNT {name} | {k} | {c}") }
    for (k, c) in &only_new { println!("KIND {name} | ONLY HERE | {c} | {k}") }
    for (k, c) in &both { println!("KIND {name} | MAIN TOO | {c} | {k}") }
    for (k, c) in &only_old { println!("KIND {name} | ONLY MAIN | {c} | {k}") }
}
fn sessions(part: u64, mode: Mode) {
    let Some(n) = std::env::var("SESSIONS").ok().and_then(|s| s.parse::<u64>().ok()) else { return };
    let base = 1_000_000 * (part + 1) + std::env::var("SEED_BASE").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    compare(&format!("random {part} {mode:?}"), (base..base + n).map(|seed| (format!("seed {seed}"), draw(seed, mode))), mode == Mode::Right);
}
#[test] fn random_0() { sessions(0, Mode::Right) }
#[test] fn random_1() { sessions(1, Mode::Wrong) }
#[test] fn random_2() { sessions(2, Mode::Wrong) }
#[test] fn random_3() { sessions(3, Mode::Late) }
#[test] fn random_4() { sessions(4, Mode::Late) }
#[test] fn random_5() { sessions(5, Mode::Late) }
#[test] fn random_6() { sessions(6, Mode::Any) }
#[test] fn random_7() { sessions(7, Mode::Wrong) }
#[test] fn random_8() { sessions(8, Mode::First) }
#[test] fn random_9() { sessions(9, Mode::Locked) }
#[test] fn random_a() { sessions(10, Mode::LockedLate) }

/// Every press, at every moment, over every length of a wrong list, with one thing that happens meanwhile.
fn grid() -> Vec<(String, Script)> {
    let mut out = vec![];
    let presses: [(&str, &[Op]); 10] = [
        ("flatten", &[Op(7, 0, 0)]), ("lock", &[Op(8, 0, 0)]), ("close", &[Op(5, 0, 0)]), ("part", &[Op(6, 1, 0)]),
        ("flatten twice", &[Op(7, 0, 0), Op(9, 1, 0), Op(7, 0, 0)]), ("flatten thrice", &[Op(7, 0, 0), Op(9, 4, 0), Op(7, 0, 0), Op(9, 1, 0), Op(7, 0, 0)]), ("lock, then hand", &[Op(8, 0, 0), Op(9, 1, 0), Op(7, 0, 0)]),
        ("close beside an order", &[Op(3, 1, 0), Op(5, 0, 0)]), ("close beside a sale", &[Op(3, -1, 0), Op(5, 0, 0)]), ("flatten beside an order", &[Op(3, 1, 0), Op(7, 0, 0)]),
    ];
    let events: [(&str, &[Op]); 16] = [
        ("nothing", &[]), ("one off", &[Op(15, 1, 0)]), ("one off, own magic", &[Op(15, 1, 1)]), ("added", &[Op(16, 1, 1)]), ("added, one off", &[Op(16, 1, 1), Op(9, 1, 0), Op(15, 1, 0)]), ("turned", &[Op(17, 0, 0)]),
        ("closed", &[Op(15, 9, 0)]), ("stopped", &[Op(18, 0, 0)]), ("closed, opened", &[Op(15, 9, 0), Op(16, 2, 1)]), ("closed, a state, opened", &[Op(15, 9, 0), Op(9, 1, 0), Op(16, 2, 1)]),
        ("link", &[Op(19, 1_000, 1)]), ("long link, new bridge", &[Op(19, 9_000, 0)]), ("log-out", &[Op(20, 2, 0)]), ("another login", &[Op(21, 2, 0)]), ("restart", &[Op(22, 0, 1)]), ("market fills late", &[Op(9, 2, 0), Op(14, 0, 0)]),
    ];
    for h in [1i64, -1] { for (press, how) in presses { for (event, what) in events { for wrong in [1usize, 2, 3, 40] { for at in 0..3usize { for (deal, list) in [(0, 0), (1, 0), (4, 0), (0, 1), (0, 4), (4, 4)] { for extra in 0..4usize {
        // The list goes wrong before the press, with it, or as the bridge looks for the position.
        let (lock, stop) = (extra % 2 == 1, extra < 2);
        let mut s = vec![Op(0, 3 * h, 0)];
        if stop { s.extend([Op(1, 3, 0), Op(26, 0, 0), Op(9, 2, 0)]) }
        if lock { s.extend([Op(27, 0, 0), Op(9, 1, 0)]) }
        s.extend([Op(11, list, 0), Op(12, deal, 0)]);
        if at == 0 { s.extend([Op(10, 1, 0), Op(9, 1, 0)]) }
        s.extend(how.iter().map(|o| if o.0 == 3 { Op(3, o.1 * h, 0) } else { *o }));
        if at == 1 { s.push(Op(10, 1, 0)) }
        if at == 2 { s.extend([Op(25, 1, 0), Op(26, 0, 0), Op(10, 1, 0)]) } else { s.push(Op(26, 0, 0)) }
        s.push(Op(14, 0, 0));
        if wrong > 1 { s.push(Op(9, 1, 0)) }
        s.extend(what.iter().map(|o| if o.0 == 16 { Op(16, o.1 * h, o.2) } else { *o }));
        s.push(Op(9, wrong.saturating_sub(1).max(1) as i64, 0));
        s.push(Op(10, 0, 0));
        s.push(Op(9, 6, 0));
        out.push((format!("{press} / {event} / wrong {wrong} / at {at} / deals {deal} lists {list} late / lock {lock} stop {stop} / side {h}"), s));
    } } } } } } }
    out
}
fn part_of_grid(part: usize) {
    if std::env::var("GRID").is_err() { return }
    compare(&format!("grid {part}"), grid().into_iter().enumerate().filter(|(n, _)| n % 2 == part).map(|(_, s)| s), false);
}
#[test] fn grid_0() { part_of_grid(0) }
#[test] fn grid_1() { part_of_grid(1) }

/// Under the lock: the exits that stay are named, once, and again for a later position; and can be cancelled.
fn stays() -> Vec<(String, Script)> {
    let mut out = vec![];
    for h in [1i64, -1] { for exits in 1..=3i64 { for wrong in [1i64, 2, 3, 5, 8, 40] { for late in 0..=4i64 { for later in 0..7usize { for cancel in 0..2i64 {
        let mut s = vec![Op(0, 3 * h, 0), Op(1, 3, 0), Op(26, 0, 0), Op(9, 2, 0)];
        for k in 1..exits { s.extend([Op(if k == 1 { 2 } else { 1 }, k, 0), Op(26, 0, 0), Op(9, 1, 0)]) }
        s.extend([Op(27, 0, 0), Op(9, 1, 0), Op(12, late, 0), Op(11, late, 0), Op(10, 1, 0), Op(9, wrong, 0)]);
        if cancel == 1 { s.extend([Op(24, exits - 1, 0), Op(26, 0, 0), Op(9, 3, 0)]) }
        match later {
            0 => {}
            1 => s.extend([Op(10, 0, 0), Op(9, 6, 0), Op(10, 1, 0), Op(9, 9, 0)]),
            2 => s.extend([Op(17, 0, 0), Op(10, 0, 0), Op(9, 8, 0), Op(10, 1, 0), Op(9, 12, 0)]),
            3 => s.extend([Op(15, 9, 0), Op(9, 1, 0), Op(16, 2 * h, 1), Op(10, 0, 0), Op(9, 8, 0), Op(10, 1, 0), Op(9, 12, 0)]),
            4 => s.extend([Op(16, h, 1), Op(9, 8, 0), Op(10, 0, 0), Op(9, 6, 0), Op(10, 1, 0), Op(9, 12, 0)]),
            5 => s.extend([Op(23, 0, 0), Op(9, 8, 0), Op(10, 0, 0), Op(9, 6, 0), Op(10, 1, 0), Op(9, 12, 0)]),
            _ => s.extend([Op(19, 1_000, 1), Op(9, 12, 0)]),
        }
        out.push((format!("stays: {exits} exits, wrong {wrong}, late {late}, later {later}, cancel {cancel}, side {h}"), s));
    } } } } } }
    out
}
#[test]
fn exits_that_stay() {
    if std::env::var("GRID").is_err() { return }
    compare("stays", stays().into_iter(), false);
}
/// Named scripts, told step by step.
#[test]
fn named() {
    let Ok(scripts) = std::env::var("SCRIPTS") else { return };
    let mut old = Old::new();
    for t in scripts.split('/').filter(|t| !t.trim().is_empty()) {
        let s = parse(t);
        let v = run(&s, true);
        let (hash, o, story) = old.ask(&s, true);
        println!("NAMED {}\n  here {:?}\n  main {o:?}\n  same requests {}\n   {}\n  ON MAIN\n   {}", words(&s), v.kinds, hash == v.hash, v.story.join("\n   "), story.join("\n   "));
    }
}


// Run with (crates/broker-mt5/tests/close_waits_run.sh; env SESSIONS, SEED_BASE, SCRIPTS, GRID=1 for the grids; dev-dependencies quantick-paper with test-support and quantick-test-support):
// # The tree before the change becomes a process that answers scripts; the tests of this tree ask it.
// set -u
// BASE=a8e2372a5a10e43c2a803a747801f60b3c008e2d
// C="cargo test --config tools/ci/test-profile.toml -p quantick-broker-mt5 --test close_waits"
// T=crates/broker-mt5/tests/close_waits.rs
// build() { $C --no-run >"$1.log" 2>&1 || { grep -E '^error' -A12 "$1.log" | head -200; exit 1; }; cp "$(grep -oE 'target/debug/deps/close_waits-[0-9a-f]+' "$1.log" | tail -1)" "/tmp/$1"; }
// if [ -z "${CHECK:-}" ]; then
//   git diff --stat $BASE origin/main -- crates/broker-mt5 crates/paper crates/trading
//   cp $T /tmp/t.rs
//   git checkout -q $BASE -- crates/broker-mt5/src crates/paper/src crates/trading/src
//   sed -i -e 's/^const NEW: bool = true;.*/const NEW: bool = false;/' -e 's/^fn on_panel.*/fn on_panel(_: \&PaperAccount, _: bool) -> Option<String> { None }/' $T
//   build old
//   git checkout -q HEAD -- crates/broker-mt5/src crates/paper/src crates/trading/src; cp /tmp/t.rs $T
// fi
// git diff --stat HEAD -- crates | tail -3
// find crates -name '*.rs' -newer /tmp/old -path '*src*' -exec touch {} + 2>/dev/null; touch crates/{broker-mt5,paper,trading}/src/lib.rs $T
// build new
// cmp /tmp/old /tmp/new && { echo "both the same"; exit 1; }
// export OLD_BIN=/tmp/old
// /tmp/new --nocapture --test-threads=4 >out.txt 2>&1; echo "exit $?"
// grep -E '^test |test result|panicked' out.txt | tail -30
// echo "=========== SUMMARY"; grep -E '^(SESSIONS|COUNT|KIND) ' out.txt | sort
// echo "=========== NAMED"; sed -n '/^NAMED/,/^test /p' out.txt | cut -c1-600
// echo "=========== EXAMPLES"; grep -vE '^(SESSIONS|COUNT|KIND) |^NAMED|own exposure at the broker at|sent: watch|--- acknowledge$' out.txt | cut -c1-330 | head -45000
// 
