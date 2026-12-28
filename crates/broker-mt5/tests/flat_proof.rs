#![allow(warnings, clippy::all, clippy::pedantic, dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
//! The real adapter over a failing exchange, a real account and a trading lock:
//! no exit is cancelled on a list that wrongly shows no position, and a real
//! close still takes it away. Lines `HAND` and `PROBE` are for a comparison with
//! the same run on an older tree.
#[path = "s10c/exchange.rs"]
mod exchange;
use exchange::{Exchange, MAGIC, SYMBOL};
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::{BracketTarget, ClosedTrade, OrderId, OrderIntent, VenueEvent};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
quantick_test_support::scratch!();

const T0: i64 = 1_800_000_000_000;
const BEAT: i64 = 2_000;

fn d(v: i64) -> Decimal { Decimal::from(v) }
fn side(s: i64) -> Side { if s > 0 { Side::Buy } else { Side::Sell } }

struct R(u64);
impl R {
    fn n(&mut self, k: u64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % k) as i64
    }
    fn one_in(&mut self, k: u64) -> bool { self.n(k) == 0 }
}

/// A request that left the app.
#[derive(Debug, Clone)]
struct Sent {
    kind: String,
    text: String,
    hand: bool,
    pressed: bool,
    at: i64,
    ticket: u64,
    /// What the cancelled order had left, bought positive.
    left: i64,
    /// Open at the exchange as it was sent, and by the deals told so far.
    net: i64,
    told: i64,
    /// Something happened at the exchange since the last state.
    unseen: bool,
}
impl Sent {
    /// A cancel nobody pressed of an exit whose position is open.
    fn wrong(&self) -> bool {
        self.kind == "cancel" && !self.hand && !self.pressed && self.net != 0 && self.left.signum() == -self.net.signum()
    }
    fn auto_cancel(&self) -> bool { self.kind == "cancel" && !self.hand && !self.pressed }
}

struct T {
    a: PaperAccount,
    x: Exchange,
    lock: LockHandle,
    dir: PathBuf,
    now: i64,
    run: u32,
    trades: u64,
    sent: Vec<Sent>,
    toasts: Vec<String>,
    /// A hand's flatten or cancel of all is still being carried out.
    sweeping: bool,
    /// Ids of the orders this run of the app placed as reductions.
    exits: BTreeSet<String>,
    /// The request each order placed by hand went out with, and those cancelled by hand.
    ids: BTreeMap<OrderId, String>,
    hand_cancelled: BTreeSet<String>,
    /// That an exit stays was said since a position was last shown.
    stays: bool,
    story: Vec<String>,
}

fn app(dir: &PathBuf, lock: &LockHandle, run: u32) -> (PaperAccount, quantick_broker_mt5::fake::FakeBridgeHandle) {
    let (link, bridge) = FakeBridge::new();
    let v = Mt5Venue::new(
        BrokerConfig { symbol: SYMBOL.into(), magic: MAGIC, deviation_points: 10, session_tag: format!("s{run}") },
        Box::new(link),
    );
    let mut a = PaperAccount::with_trades_dir(dir.join("paper"));
    a.set_symbol(SYMBOL);
    a.set_trading_lock(lock.clone());
    a.set_lock_asset("WIN");
    a.attach_broker(Box::new(v));
    a.seed(&Trade { agg_id: 1, timestamp_ms: T0, price: d(10_000), quantity: d(1), side: Side::Buy });
    (a, bridge)
}

impl T {
    fn start(dir: &ScratchDir, net: i64, rules: LockRules) -> Self {
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(T0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let dir = dir.path().to_path_buf();
        let (a, bridge) = app(&dir, &lock, 1);
        bridge.connect("bridge-1");
        let mut t = Self {
            a, x: Exchange::new(bridge, net, "demo"), lock, dir, now: T0, run: 1, trades: 1,
            sent: vec![], toasts: vec![], sweeping: false, exits: BTreeSet::new(), ids: BTreeMap::new(), hand_cancelled: BTreeSet::new(), stays: false, story: vec![],
        };
        t.poll();
        t.pump(4);
        assert_eq!(t.shown(), net);
        assert_eq!(t.a.entry_block(), None);
        t
    }
    fn lock_day(&self) { self.lock.lock_now(self.a.lock_at()).unwrap(); }

    /// Take what the app sent off the wire, and judge it.
    fn drain(&mut self, hand: bool) {
        for line in self.x.bridge.take_sent() {
            let kind = line["type"].as_str().unwrap().to_owned();
            let ticket = line["order"].as_u64().unwrap_or(0);
            let left = self.x.queue.iter().find(|o| o.ticket == ticket).map_or(0, |o| o.left);
            let mut text = kind.clone();
            for key in ["side", "kind", "volume", "price", "order", "position"] {
                if !line[key].is_null() { text += &format!(" {key}={}", line[key]).replace('"', ""); }
            }
            let tag = self.x.queue.iter().find(|o| o.ticket == ticket).map(|o| o.tag.clone());
            let owed = kind == "cancel" && tag.is_some_and(|tag| self.hand_cancelled.contains(&tag));
            self.sent.push(Sent {
                kind, text, hand, pressed: self.sweeping || owed, unseen: self.x.unseen(), at: self.now, ticket, left, net: self.x.net, told: self.x.told_net(),
            });
            self.x.inbox.push_back(line);
        }
        if self.shown() != 0 { self.stays = false; }
        if let Some(toast) = self.a.take_toast() {
            if toast.contains(STAYS) { self.stays = true; }
            self.story.push(format!("{} ms, open {} shown {}: {toast}", self.now - T0, self.x.net, self.shown()));
            self.toasts.push(toast);
        }
    }
    fn poll(&mut self) {
        self.x.now = self.now;
        self.a.poll_broker(self.now);
        self.drain(false);
    }
    /// The bridge answers what waits, with no state.
    fn answer(&mut self) { self.x.now = self.now; self.x.accept(); self.poll(); }
    /// `states` heartbeats, the window painting between them.
    fn pump(&mut self, states: usize) {
        for _ in 0..states {
            for _ in 0..3 { self.now += BEAT / 4; self.poll(); }
            self.now += BEAT / 4;
            self.x.now = self.now;
            self.x.accept();
            self.x.state();
            self.poll();
            if self.sweeping && !self.a.broker().unwrap().exit_waits() && self.x.inbox.is_empty() { self.sweeping = false; }
        }
    }
    fn silent(&mut self, ms: i64) { for _ in 0..ms / 500 { self.now += 500; self.poll(); } }
    fn shown(&self) -> i64 { self.a.position_summary().map_or(0, |o| o.quantity.to_i64().unwrap() * if o.side == Side::Buy { 1 } else { -1 }) }
    fn hand<X>(&mut self, act: impl FnOnce(&mut PaperAccount) -> X) -> X {
        self.drain(false);
        let out = act(&mut self.a);
        self.drain(true);
        out
    }
    /// Place one order by hand; whether it went.
    fn place(&mut self, i: OrderIntent) -> bool {
        let (from, shown, signed) = (self.sent.len(), self.shown(), i.quantity.to_i64().unwrap() * if i.side == Side::Buy { 1 } else { -1 });
        let placed = self.hand(|a| a.try_place_intent(i)).unwrap_or_default();
        let went = self.sent[from..].iter().any(|s| s.kind == "submit");
        let id = placed.iter().find_map(|e| match e { VenueEvent::Placed(order) => Some(order.id), _ => None });
        if let (true, Some(id)) = (went, id) {
            let tag = self.x.inbox.back().unwrap()["id"].as_str().unwrap().to_owned();
            self.ids.insert(id, tag);
        }
        if went && signed.signum() == -shown.signum() && signed.abs() <= shown.abs() {
            let id = self.x.inbox.back().unwrap()["id"].as_str().unwrap().to_owned();
            self.exits.insert(id);
        }
        went
    }
    /// Cancel by hand; the app may send it only once the broker named the order.
    fn cancel(&mut self, id: OrderId) {
        let ticket = self.a.venue_ref(BracketTarget::Order(id));
        let named = ticket.and_then(|ticket| self.x.queue.iter().find(|o| o.ticket == ticket)).map(|o| o.tag.clone());
        if let Some(tag) = named.or_else(|| self.ids.get(&id).cloned()) { self.hand_cancelled.insert(tag); }
        self.hand(|a| a.cancel_order(id));
    }
    /// Protect a position on side `h` with a stop, or take profit with a limit.
    fn stop(&mut self, h: i64, q: i64) -> bool { self.place(OrderIntent::stop(side(-h), d(q), d(10_000 - 50 * h))) }
    fn target(&mut self, h: i64, q: i64) -> bool { self.place(OrderIntent::limit(side(-h), d(q), d(10_000 + 50 * h))) }
    fn drop_link(&mut self, same: bool, ms: i64) {
        self.x.bridge.disconnect();
        self.silent(ms);
        let instance = self.x.new_session(same);
        self.x.bridge.connect(&instance);
        self.poll();
    }
    fn restart(&mut self, same: bool) {
        self.run += 1;
        let (a, bridge) = app(&self.dir, &self.lock, self.run);
        self.a = a;
        self.x.bridge = bridge;
        let instance = self.x.new_session(same);
        self.x.bridge.connect(&instance);
        self.exits.clear();
        self.ids.clear();
        self.sweeping = false;
        self.poll();
    }
    fn ack(&mut self) -> bool {
        let Some(revision) = self.a.broker().map(|b| b.reconcile().revision) else { return false };
        self.a.ack_reconcile(revision, self.now).is_ok()
    }
    /// Acknowledge only what is shown and not yet accepted.
    fn ack_shown(&mut self) -> bool {
        let report = self.a.broker().unwrap().reconcile();
        let shown = report.unacked().next().is_some();
        drop(report);
        shown && self.ack()
    }
    fn print(&mut self, price: i64) {
        self.trades += 1;
        self.x.price = price;
        self.a.on_trade(&Trade { agg_id: self.trades, timestamp_ms: self.now, price: d(price), quantity: d(1), side: Side::Buy });
        self.drain(false);
    }
    fn cancels(&self) -> usize { self.sent.iter().filter(|s| s.auto_cancel()).count() }
    fn rests(&self, close: bool) -> usize { self.x.queue.iter().filter(|o| o.kind != "market" && o.close == close).count() }
    /// An exit the app shows rests with no position, and that was not said.
    fn silent_exit(&self, case: &str) {
        let left: Vec<_> = self.x.queue.iter().filter(|o| self.exits.contains(&o.tag)).collect();
        if left.is_empty() || self.x.net != 0 || self.a.working_orders().is_empty() { return }
        let word = if self.stays { "SAID" } else { "SILENT" };
        let broker = self.a.broker().unwrap();
        let would: Vec<_> = self.a.working_orders().iter().map(|o| (o.quantity, self.a.would_open(o))).collect();
        println!("{word} {case} || left {} shown {} proven {} block {:?} waits {} would {would:?} || {}", left.len(), self.shown(), broker.position_proven(), self.a.entry_block(), broker.exit_waits(), self.story.iter().rev().take(9).rev().cloned().collect::<Vec<_>>().join(" ## "));
    }
    fn told(&self, words: &str) -> usize { self.toasts.iter().filter(|t| t.contains(words)).count() }
}

const STAYS: &str = "lists no position";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock { Day, Stop, Size }
fn rules(of: Lock) -> LockRules {
    let mut rules = LockRules::default();
    match of {
        Lock::Day => {}
        Lock::Stop => { rules.stop.enabled = true; rules.stop.max_points_per_contract = d(500); }
        Lock::Size => { rules.max_size.enabled = true; rules.max_size.contracts = d(1); }
    }
    rules
}
/// Long or short 2 with its exit resting, placed through the account.
fn protected(dir: &ScratchDir, h: i64, of: Lock, lock_first: bool, both: bool) -> T {
    let mut t = T::start(dir, 2 * h, rules(of));
    if lock_first && of == Lock::Day { t.lock_day(); }
    assert!(t.stop(h, 2), "{:?}", t.toasts);
    t.answer();
    t.pump(1);
    if both { assert!(t.target(h, 2), "{:?}", t.toasts); t.answer(); }
    t.pump(2);
    if of == Lock::Day { t.lock_day(); }
    t.pump(1);
    assert_eq!(t.rests(false), 1 + usize::from(both));
    assert_eq!(t.a.working_orders().len(), 1 + usize::from(both));
    t.toasts.clear();
    t
}

struct Failures(Vec<String>);
impl Failures {
    fn check(&mut self, ok: bool, what: String) { if !ok { println!("FAIL {what}"); self.0.push(what); } }
    fn end(self, name: &str, cases: usize) {
        println!("RESULT {name}: {cases} cases, {} failures", self.0.len());
    }
}

/// 1. A wrong list of nothing in every shape.
#[test]
fn a_wrong_list_cancels_nothing() {
    let mut f = Failures(vec![]);
    let mut n = 0;
    let names = [
        "once", "twice", "a minute", "again and again", "same bridge back", "new bridge back", "long drop", "log-out",
        "log-in while right", "log-in slow answer", "another login", "restart", "restart, new bridge", "acknowledged", "older than its fill",
    ];
    for h in [1, -1] { for of in [Lock::Day, Lock::Stop, Lock::Size] { for first in [false, true] { for wrong in [1u8, 2] { for both in [false, true] { for name in names {
        if first && of != Lock::Day { continue }
        n += 1;
        let dir = ScratchDir::new("s10c-1");
        let mut t = protected(&dir, h, of, first, both);
        let case = format!("{name}, side {h}, {of:?}, locked first {first}, wrong {wrong}, both {both}");
        t.x.wrong = wrong;
        let mut restarted = false;
        match name {
            "once" => t.pump(1),
            "twice" => t.pump(2),
            "a minute" => t.pump(30),
            "again and again" => for k in 1..12 { t.x.wrong = wrong; t.pump(k % 5 + 1); t.x.wrong = 0; t.pump(k % 3 + 1); },
            "same bridge back" => { t.pump(2); t.drop_link(true, 1_000); t.pump(20) }
            "new bridge back" => { t.pump(2); t.drop_link(false, 1_000); t.pump(20) }
            "long drop" => { t.x.wrong = 0; t.drop_link(false, 30_000); t.x.wrong = wrong; t.pump(20) }
            "log-out" => { t.pump(1); t.x.logged_out = true; t.pump(5); t.x.logged_out = false; t.pump(20) }
            "log-in while right" => { t.x.wrong = 0; t.x.logged_out = true; t.pump(5); t.x.logged_out = false; t.x.wrong = wrong; t.pump(20) }
            "log-in slow answer" => {
                // The bridge does not answer the re-read: positions are taken as listed.
                t.x.logged_out = true; t.pump(3); t.x.logged_out = false; t.x.hold_replies = true; t.pump(10); t.x.release_replies(); t.pump(10)
            }
            "another login" => { t.x.other_login = true; t.pump(4); t.x.other_login = false; t.pump(20) }
            "restart" => { t.pump(2); t.restart(true); t.pump(20); restarted = true }
            "restart, new bridge" => { t.restart(false); t.pump(20); restarted = true }
            "acknowledged" => { t.pump(5); t.ack(); t.pump(2); t.ack(); t.pump(20) }
            _ => { t.x.wrong = 0; t.x.lag = Some((0, 0, d(0))); t.pump(12); t.x.lag = None }
        }
        f.check(t.cancels() == 0, format!("{case}: {} cancels while wrong, {:?}", t.cancels(), t.toasts));
        let long_enough = !matches!(name, "once" | "twice" | "again and again");
        let said = t.told(STAYS);
        if long_enough && !restarted && wrong == 1 && std::env::var("OLD").is_err() {
            // After another login the app no longer watches the order, now and before.
            let due = usize::from(name != "another login");
            f.check(said == due, format!("{case}: told {said} times: {:?}", t.toasts));
        }
        if name == "once" || name == "twice" { f.check(said == 0, format!("{case}: told too early {:?}", t.toasts)); }
        t.x.wrong = 0;
        t.pump(6);
        f.check(t.cancels() == 0, format!("{case}: cancelled after the right list"));
        f.check(t.rests(false) == 1 + usize::from(both), format!("{case}: rests {}", t.rests(false)));
        f.check(t.shown() == 2 * h, format!("{case}: shown {}", t.shown()));
        // All works on: exits by hand go out at once.
        if t.a.entry_block().is_some() { t.ack(); t.pump(3); }
        let block = t.a.entry_block();
        f.check(block.is_none(), format!("{case}: still blocked {block:?}"));
        let from = t.sent.len();
        t.hand(|a| a.close_half(d(1)));
        t.answer(); t.x.fill_market(); t.pump(3);
        f.check(t.x.net == h && t.shown() == h, format!("{case}: close of 1 left {} shown {}; {:?}", t.x.net, t.shown(), &t.sent[from..]));
        f.check(t.cancels() == 0, format!("{case}: the order now larger was cancelled"));
        // And a real close of the rest takes it away, if this run knows the order.
        t.x.elsewhere(-h, "client", 0);
        t.pump(12);
        if !restarted {
            f.check(t.rests(false) == 0, format!("{case}: {} left after the real close; block {:?} {:?}", t.rests(false), t.a.entry_block(), t.toasts));
        } else { println!("PROBE after {case}: {} of its orders left after the real close", t.rests(false)); }
    } } } } } }
    f.end("wrong list", n);
}

/// 2. Real closes: when the cancel goes out, in states and seconds after it.
#[test]
fn a_real_close_takes_the_exit_away() {
    let mut f = Failures(vec![]);
    let mut n = 0;
    let mut waits = BTreeMap::<String, Vec<i64>>::new();
    let ways = ["hand", "its stop", "its target", "protective sl", "protective tp", "terminal", "terminal in parts", "hand in parts", "turned at the terminal", "added, then all at the terminal", "wrong list first", "wrong list after"];
    for h in [1, -1] { for of in [Lock::Day, Lock::Stop, Lock::Size] { for way in ways { for deal_late in 0..=5usize { for list_late in 0..=5usize {
        n += 1;
        let dir = ScratchDir::new("s10c-2");
        let mut t = protected(&dir, h, of, false, true);
        let case = format!("{way}, side {h}, {of:?}, deal {deal_late} late, list {list_late} late");
        let was = (t.x.net, t.x.position, t.x.average);
        if way == "wrong list first" { t.x.wrong = 1; t.pump(6); t.x.wrong = 0; }
        t.x.hold_deals(deal_late > 0);
        if list_late > 0 { t.x.lag = Some(was) }
        match way {
            "hand" => { t.hand(|a| a.close_position()); t.answer(); t.x.fill_market() }
            "its stop" => { let at = t.x.queue.iter().position(|o| o.kind == "stop").unwrap(); t.x.fill(at, 9) }
            "its target" => { let at = t.x.queue.iter().position(|o| o.kind == "limit").unwrap(); t.x.fill(at, 9) }
            "protective sl" => t.x.elsewhere(-2 * h, "sl", MAGIC),
            "protective tp" => t.x.elsewhere(-2 * h, "tp", MAGIC),
            "terminal" | "wrong list first" | "wrong list after" => t.x.elsewhere(-2 * h, "client", 0),
            "terminal in parts" => { t.x.elsewhere(-h, "client", 0); t.pump(1); t.x.elsewhere(-h, "client", 0) }
            "hand in parts" => { t.hand(|a| a.close_half(d(1))); t.answer(); t.x.fill_market(); t.pump(1);
                // Until its deal is read the app may hold the second close back.
                t.hand(|a| a.close_half(d(1))); t.answer(); t.x.fill_market(); if t.x.net != 0 { t.x.elsewhere(-t.x.net, "client", 0) } }
            "turned at the terminal" => t.x.elsewhere(-3 * h, "client", MAGIC),
            _ => { t.x.elsewhere(h, "client", 0); t.pump(1); t.x.elsewhere(-3 * h, "client", 0) }
        }
        if way == "wrong list after" { t.x.wrong = 1 }
        assert_eq!(t.cancels(), 0, "{case}: before the close");
        let (closed, left) = (t.now, t.rests(false));
        let mut gone = None;
        for state in 1..=30usize {
            if state > deal_late { t.x.hold_deals(false) }
            if state > list_late { t.x.lag = None }
            t.pump(1);
            let auto: BTreeSet<u64> = t.sent.iter().filter(|s| s.auto_cancel()).map(|s| s.ticket).collect();
            if auto.len() == left && left > 0 { gone = Some((state as i64, t.now - closed)); break }
        }
        f.check(t.sent.iter().all(|s| !s.wrong()), format!("{case}: cancelled while open"));
        match gone {
            None => f.check(false, format!("{case}: {} never cancelled in 30 states; net {} shown {} block {:?} {:?}", t.rests(false), t.x.net, t.shown(), t.a.entry_block(), t.toasts)),
            Some((states, ms)) => {
                assert_eq!(ms, states * BEAT);
                waits.entry(format!("later of deal and list {} late, deal {} list", deal_late.max(list_late), if deal_late > list_late { "after" } else if deal_late < list_late { "before" } else { "with" })).or_default().push(states - deal_late.max(list_late) as i64);
                waits.entry(format!("way {way}, nothing late: {}", deal_late + list_late == 0)).or_default().push(states);
            }
        }
        t.x.hold_deals(false); t.x.lag = None; t.pump(4);
        f.check(t.rests(false) == 0, format!("{case}: rests at the end"));
        f.check(t.shown() == t.x.net, format!("{case}: shown {} of {}", t.shown(), t.x.net));
    } } } } }
    for (k, v) in &waits {
        let mean = v.iter().sum::<i64>() as f64 / v.len() as f64;
        println!("WAIT {k}: {} cases, states min {} mean {mean:.1} max {}, at most {} s", v.len(), v.iter().min().unwrap(), v.iter().max().unwrap(), v.iter().max().unwrap() * 2);
    }
    f.end("real close", n);
}

/// 3. The hand is never held back: what every press sends, for the comparison.
#[test]
fn a_press_goes_out_at_once_during_a_wrong_list() {
    let mut f = Failures(vec![]);
    let mut n = 0;
    for h in [1, -1] { for locked in [false, true] { for wrong in [0u8, 1, 2] { for moment in ["1 state", "2 states", "5 states", "30 states", "link back", "log-in", "acknowledged"] { for press in ["cancel", "cancel all", "flatten", "flatten button", "close", "half", "kill switch", "reverse"] {
        n += 1;
        let dir = ScratchDir::new("s10c-3");
        let mut t = protected(&dir, h, Lock::Day, false, false);
        if !locked { // the same with no lock at all
            drop(t);
            t = T::start(&dir, 2 * h, LockRules::default());
            assert!(t.stop(h, 2));
            t.answer(); t.pump(3);
        }
        t.x.wrong = wrong;
        match moment {
            "1 state" => t.pump(1), "2 states" => t.pump(2), "5 states" => t.pump(5), "30 states" => t.pump(30),
            "link back" => { t.drop_link(true, 1_000); t.pump(3) }
            "log-in" => { t.x.logged_out = true; t.pump(2); t.x.logged_out = false; t.pump(3) }
            _ => { t.pump(5); t.ack(); t.pump(2) }
        }
        let resting = t.x.queue.iter().any(|o| o.kind == "stop");
        let id = t.a.working_orders().first().map(|o| o.id);
        let from = t.sent.len();
        t.toasts.clear();
        match press {
            "cancel" => { if let Some(id) = id { t.hand(|a| a.cancel_order(id)); } }
            "cancel all" => { t.hand(|a| a.cancel_all_orders()); }
            "flatten" => { t.sweeping = true; t.hand(|a| a.flatten()); }
            "flatten button" => { t.sweeping = true; t.hand(|a| a.flatten_by_hand()); }
            "close" => { t.hand(|a| a.close_position()); }
            "half" => { t.hand(|a| a.close_half(d(1))); }
            "reverse" => { t.hand(|a| a.reverse_position(quantick_trading::Bracket::none())); }
            _ => { t.sweeping = true; t.hand(|a| a.halt_all()); }
        }
        let at_once: Vec<String> = t.sent[from..].iter().map(|s| s.text.clone()).collect();
        let words = t.toasts.join(" | ");
        let case = format!("side {h} locked {locked} wrong {wrong} after {moment}: {press}");
        let must = match press { "cancel" | "cancel all" | "flatten" | "flatten button" => Some("cancel"), "kill switch" => Some("halt"), "close" | "half" if wrong == 0 => Some("close"), _ => None };
        // Where the terminal lists no order there is none to cancel by hand.
        if let Some(must) = must && (must != "cancel" || (resting && id.is_some())) {
            f.check(at_once.iter().any(|s| s.starts_with(must)), format!("{case}: no {must} went at once: {at_once:?} {words}"));
        }
        let from = t.sent.len();
        t.answer(); t.x.fill_market(); t.pump(3);
        t.x.wrong = 0;
        for _ in 0..4 { t.pump(1); t.x.fill_market() }
        let later: Vec<String> = t.sent[from..].iter().map(|s| s.text.clone()).collect();
        println!("HAND {case} (order resting {resting}): at once {at_once:?}; said [{words}]; later {later:?}; ends net {} orders {}", t.x.net, t.rests(false));
    } } } } }
    f.end("by hand", n);
}

fn loss_rules() -> LockRules {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true; // 1,000 points and 100 past it
    rules
}
fn lost(points: i64) -> ClosedTrade { ClosedTrade::new(Side::Buy, d(1), d(10_000), d(10_000 - points), T0, T0 + 1) }

/// 4. The lock's own flatten falling due.
#[test]
fn the_locks_flatten_waits_for_the_position() {
    let mut f = Failures(vec![]);
    let mut n = 0;
    for h in [1, -1] { for wrong in [1u8, 2] { for states in [1usize, 2, 5, 30] { for why in ["loss counted while wrong", "price falls while the link is down", "price falls, new bridge", "price falls while logged out", "wrong beside the print"] {
        n += 1;
        let dir = ScratchDir::new("s10c-4");
        let mut t = T::start(&dir, 2 * h, loss_rules());
        assert!(t.stop(h, 2)); t.answer(); t.pump(3);
        let case = format!("{why}, side {h}, wrong {wrong} for {states}");
        let bad = 10_000 - 600 * h;
        match why {
            "loss counted while wrong" => { t.x.wrong = wrong; t.pump(1); let at = t.a.lock_at(); t.lock.record_close(at, &lost(1_200)); }
            "price falls while the link is down" | "price falls, new bridge" => {
                t.x.bridge.disconnect(); t.poll(); t.print(bad); t.silent(1_000);
                t.x.wrong = wrong; let i = t.x.new_session(why == "price falls while the link is down"); t.x.bridge.connect(&i); t.poll();
            }
            "price falls while logged out" => { t.x.logged_out = true; t.pump(2); t.print(bad); t.pump(1); t.x.wrong = wrong; t.x.logged_out = false; }
            _ => { t.x.wrong = wrong; t.pump(1); t.print(bad) }
        }
        t.pump(states);
        f.check(!t.sent.iter().any(|s| s.kind == "cancel" || s.kind == "close"), format!("{case}: sent {:?}", t.sent.iter().filter(|s| s.kind == "cancel" || s.kind == "close").collect::<Vec<_>>()));
        let from = t.sent.len();
        t.x.wrong = 0;
        let mut after = None;
        for k in 1..=10 { t.pump(1); t.print(bad); if after.is_none() && t.sent[from..].iter().any(|s| s.kind == "close" || s.kind == "cancel") { after = Some(k) } t.answer(); t.x.fill_market(); }
        t.pump(6);
        f.check(t.x.net == 0 && t.rests(false) == 0, format!("{case}: after the right list net {} orders {} {:?} | {:?}", t.x.net, t.rests(false), t.toasts, t.a.take_lock_close()));
        println!("PROBE flatten {case}: out {after:?} states after the right list; closes sent {}", t.sent.iter().filter(|s| s.kind == "close").count());
        f.check(t.sent.iter().filter(|s| s.kind == "close").count() == 1, format!("{case}: closes {:?}", t.sent.iter().filter(|s| s.kind == "close").collect::<Vec<_>>()));
    } } } }
    // A real close at a loss: the resting entries go.
    for h in [1, -1] { for way in ["terminal", "protective sl", "hand"] { for late in 0..5usize { for wrong_before in [false, true] {
        n += 1;
        let dir = ScratchDir::new("s10c-4b");
        let mut t = T::start(&dir, 2 * h, loss_rules());
        assert!(t.place(OrderIntent::limit(side(h), d(1), d(10_000 - 900 * h)))); t.answer(); t.pump(3);
        if wrong_before { t.x.wrong = 1; t.pump(5); t.x.wrong = 0; t.pump(6); }
        t.x.price = 10_000 - 600 * h;
        t.x.hold_deals(late > 0);
        match way { "terminal" => t.x.elsewhere(-2 * h, "client", 0), "protective sl" => t.x.elsewhere(-2 * h, "sl", MAGIC), _ => { t.hand(|a| a.close_position()); t.answer(); t.x.fill_market() } }
        t.pump(late); t.x.hold_deals(false); t.pump(10);
        f.check(t.rests(false) == 0, format!("entry after a real close by {way}, side {h}, deal {late} late, wrong before {wrong_before}: still rests; {:?}", t.toasts));
    } } } }
    f.end("lock flatten", n);
}

/// What only the comparison can judge: flat since the first list.
#[test]
fn probes() {
    for h in [1, -1] { for between in ["one state", "link down", "link down, new bridge", "two states"] {
        let dir = ScratchDir::new("s10c-5");
        let mut t = T::start(&dir, 0, loss_rules());
        assert!(t.place(OrderIntent::limit(side(h), d(2), d(10_000 - 10 * h)))); t.answer(); t.pump(1);
        assert!(t.place(OrderIntent::limit(side(h), d(1), d(10_000 - 900 * h)))); t.answer(); t.pump(2);
        let link = between.starts_with("link");
        if link { t.x.bridge.disconnect(); t.silent(1_000) }
        t.x.fill(0, 9);
        if between == "two states" { t.pump(1) }
        t.x.price = 10_000 - 700 * h;
        t.x.elsewhere(-2 * h, "sl", MAGIC);
        if link { let i = t.x.new_session(between == "link down"); t.x.bridge.connect(&i); t.poll() }
        t.pump(15);
        let left = t.rests(false);
        if left > 0 { t.x.price = 10_000 - 900 * h; t.x.fill(0, 9); let from = t.sent.len(); t.pump(2); t.x.fill_market(); t.pump(6); t.toasts.push(format!("THEN IT FILLED: sent {:?}, ends net {}, notice {:?}", t.sent[from..].iter().map(|s| s.text.clone()).collect::<Vec<_>>(), t.x.net, t.a.take_lock_close())); }
        println!("PROBE flat start, side {h}, opened and lost 1,400 within {between}: entries left resting on the locked day {} (block {:?}); said {:?}", left, t.a.entry_block(), t.toasts);
    } }
    // An exit whose position opened and closed around one list.
    for h in [1, -1] { for first_wrong in [false, true] {
        let dir = ScratchDir::new("s10c-6");
        let mut t = T::start(&dir, 2 * h, LockRules::default());
        t.lock_day();
        t.x.wrong = u8::from(first_wrong);
        t.restart(true); t.pump(3); t.x.wrong = 0; t.pump(4);
        let blocked = t.a.entry_block();
        let went = t.stop(h, 2); t.answer(); t.pump(3);
        t.x.elsewhere(-2 * h, "client", 0); t.pump(20);
        println!("PROBE restart, first list wrong {first_wrong}, side {h}: block {blocked:?}, new stop went {went}; after a real close {} left, block {:?}, said {:?}", t.rests(false), t.a.entry_block(), t.toasts);
    } }
}

/// An acknowledgement while the list still shows what the deals already closed.
#[test]
fn acknowledged_behind_its_deals() {
    for h in [1, -1] { for behind in 1..=5usize { for at in 0..=behind { for after_wrong in [false, true] {
        let dir = ScratchDir::new("s10c-7");
        let mut t = protected(&dir, h, Lock::Day, false, false);
        if after_wrong { t.x.wrong = 1; t.pump(4); t.x.wrong = 0; t.pump(1); }
        t.x.lag = Some((t.x.net, t.x.position, t.x.average));
        t.x.elsewhere(-2 * h, "client", 0);
        let mut pressed = String::new();
        for k in 0..=behind {
            if k == at {
                let report = t.a.broker().unwrap().reconcile();
                let open = report.mismatches.iter().filter(|m| !report.acked.contains(m)).count();
                let ok = t.ack();
                pressed = format!("{open} mismatches shown, taken {ok}");
            }
            if k < behind { t.pump(1) }
        }
        t.x.lag = None;
        t.pump(40);
        println!("ACK side {h}, list {behind} states behind a real close, acknowledged after {at} ({pressed}), wrong list before {after_wrong}: exits left {} after 80 s, told {}, block {:?}", t.rests(false), t.told(STAYS), t.a.entry_block().is_some());
    } } } }
}

/// What was taken away, unpressed, while a position was open and stayed so.
fn outcome(t: &T) -> String {
    let closed_after = |s: &Sent| t.sent.iter().any(|c| c.kind == "close" && c.at >= s.at && c.at <= s.at + 4 * BEAT);
    let taken: Vec<&Sent> = t.sent.iter().filter(|s| s.auto_cancel() && s.net != 0 && !closed_after(s)).collect();
    let exits: Vec<&&Sent> = taken.iter().filter(|s| s.left.signum() == -s.net.signum()).collect();
    let late = exits.iter().filter(|s| s.unseen || s.told != s.net).count();
    format!("exits taken {}, exits taken with a deal unread {late}, entries taken {}, ends {}", exits.len() - late, taken.len() - exits.len(), t.x.net)
}
fn end_of(t: &mut T, name: &str, key: String) {
    let taken = outcome(t);
    let acks = t.toasts.iter().rfind(|t| t.ends_with(" acknowledged")).cloned().unwrap_or_default();
    if t.a.entry_block().is_some() { t.ack(); t.pump(3); t.ack(); t.pump(1); }
    if t.x.net != 0 { t.x.elsewhere(-t.x.net, "client", 0); }
    for _ in 0..14 { t.pump(1); t.x.fill_market(); }
    let exits = t.x.queue.iter().filter(|o| t.exits.contains(&o.tag)).count();
    t.silent_exit(&format!("{name} {key}"));
    println!("CASE {name} | {key} | {taken}, exits left {exits}, all left {}, blocked {}, brief {} | {acks} exchange {} | sent {:?}", t.rests(false), usize::from(t.a.entry_block().is_some()), usize::from(t.x.listed_too_late()), t.x.log.join(", "), t.sent.iter().filter(|s| s.kind != "watch").map(|s| s.text.clone()).collect::<Vec<_>>());
}

/// A position that opens and closes unseen, in parts, across a break.
#[test]
fn unseen() {
    let breaks = ["none", "restart", "restart into wrong", "log-in", "log-in into wrong", "new bridge", "new bridge into wrong", "another login"];
    let stories = ["filled, stopped", "in parts, off in parts at the terminal", "filled, one off", "filled, stopped, terminal opens", "terminal opens in parts, closes", "terminal opens in parts, one off", "terminal opens, one off", "part, off, part, off", "exit fills, terminal opens", "break between two parts, one off", "break between two parts, all off"];
    let views = ["one state", "a state each", "wrong until the end", "deals late", "list behind"];
    for h in [1, -1] { for held in [false, true] { for broken in breaks { for story in stories { for view in views { for lock in ["loss after", "day after", "day before"] {
        let dir = ScratchDir::new("s10c-8");
        let mut t = T::start(&dir, 0, loss_rules());
        assert!(t.place(OrderIntent::limit(side(h), d(2), d(10_000 - 10 * h)))); t.answer(); t.pump(1);
        assert!(t.place(OrderIntent::limit(side(h), d(1), d(10_000 - 900 * h)))); t.answer(); t.pump(2);
        let a = t.x.queue[0].ticket;
        if held { t.x.fill(0, 1); t.pump(2); assert!(t.stop(h, 1), "{:?}", t.toasts); t.answer(); t.pump(2); }
        if lock == "day before" { t.lock_day(); t.pump(1); }
        t.x.wrong = u8::from(broken.ends_with("wrong") || view == "wrong until the end");
        // One part is history already as the first list comes.
        if story.starts_with("break between") { if let Some(at) = t.x.queue.iter().position(|o| o.ticket == a) { t.x.fill(at, 1) } }
        match broken {
            "none" => {}
            "restart" | "restart into wrong" => { t.restart(true); t.pump(3) }
            "log-in" | "log-in into wrong" => { t.x.logged_out = true; t.pump(1); t.x.logged_out = false; t.pump(3) }
            "another login" => { t.x.other_login = true; t.pump(1); t.x.other_login = false; t.pump(3) }
            _ => { t.drop_link(false, 1_000); t.pump(3) }
        }
        if view != "wrong until the end" { t.x.wrong = 0 }
        let was = (t.x.net, t.x.position, t.x.average);
        if view == "deals late" { t.x.hold_deals(true) }
        if view == "list behind" { t.x.lag = Some(was) }
        let part = t.x.next_order();
        // a: the own entry fills, 1: one of it; t: the terminal opens or adds 2; p: 1 of one order;
        // o: 1 off at the terminal, O: all; s: all off by a stop; x: the exit fills.
        let steps = match story { "filled, stopped" => "as", "in parts, off in parts at the terminal" => "11oO", "filled, one off" => "ao", "filled, stopped, terminal opens" => "ast",
            "terminal opens in parts, closes" => "ppO", "terminal opens in parts, one off" => "ppo", "terminal opens, one off" => "to", "part, off, part, off" => "1s1s",
            "break between two parts, one off" => "1o", "break between two parts, all off" => "1O", _ => "axt" };
        for step in steps.chars() {
            let net = t.x.net;
            match step {
                'a' | '1' => if let Some(at) = t.x.queue.iter().position(|o| o.ticket == a) { t.x.fill(at, if step == '1' { 1 } else { 9 }) },
                't' => t.x.elsewhere(2 * h, "client", MAGIC),
                'p' => t.x.elsewhere_part(part, h),
                'o' if net != 0 => t.x.elsewhere(-net.signum(), "client", 0),
                'O' if net != 0 => t.x.elsewhere(-net, "client", 0),
                's' if net != 0 => t.x.elsewhere(-net, "sl", MAGIC),
                'x' => if let Some(at) = t.x.queue.iter().position(|o| o.kind == "stop") { t.x.fill(at, 9) } else if net != 0 { t.x.elsewhere(-net, "tp", MAGIC) },
                _ => {}
            }
            if view != "one state" { t.pump(1) }
        }
        t.pump(1);
        match lock { "loss after" => { let at = t.a.lock_at(); t.lock.record_close(at, &lost(1_200)); } "day after" => t.lock_day(), _ => {} }
        t.pump(4);
        t.x.wrong = 0; t.x.hold_deals(false); t.x.lag = None;
        for _ in 0..8 { t.pump(1); t.x.fill_market(); }
        end_of(&mut t, "unseen", format!("side {h}, 1 held before {held}, break {broken}, {story}, {view}, {lock}"));
    } } } } } }
}

/// The trader's acknowledgement at every point around a close and a wrong list.
#[test]
fn acknowledged_at_every_point() {
    let stories = ["real close", "close in parts", "one off", "added, then as much off, then wrong", "one off, then wrong", "turned", "wrong", "wrong, then a real close", "real close, then wrong", "closed and opened again", "restart into wrong", "restart into wrong, then a real close"];
    for h in [1, -1] { for story in stories { for behind in 0..=3usize { for late in 0..=3usize { for at in 0..=9usize {
        let dir = ScratchDir::new("s10c-9");
        let mut t = protected(&dir, h, Lock::Day, false, false);
        let was = (t.x.net, t.x.position, t.x.average);
        if story.starts_with("restart") { t.x.wrong = 1; t.restart(true); }
        t.x.hold_deals(late > 0);
        for k in 0..=9usize {
            match (story, k) {
                ("real close" | "real close, then wrong" | "closed and opened again", 0) | ("wrong, then a real close" | "restart into wrong, then a real close", 4) => t.x.elsewhere(-2 * h, "client", 0),
                ("close in parts", 0 | 2) | ("one off" | "one off, then wrong", 0) => t.x.elsewhere(-h, "client", 0),
                ("added, then as much off, then wrong", 0) => t.x.elsewhere(2 * h, "client", MAGIC),
                ("added, then as much off, then wrong", 3) => t.x.elsewhere(-2 * h, "client", 0),
                ("closed and opened again", 1) => t.x.elsewhere(2 * h, "client", MAGIC),
                ("turned", 0) => t.x.elsewhere(-3 * h, "client", MAGIC),
                _ => {}
            }
            t.x.wrong = u8::from(match story {
                "added, then as much off, then wrong" => k >= 4,
                "one off, then wrong" | "real close, then wrong" => k >= 2,
                "wrong" | "restart into wrong" => true,
                "wrong, then a real close" | "restart into wrong, then a real close" => k < 4,
                _ => false,
            });
            t.x.lag = (k < behind).then_some(was);
            if k >= late { t.x.hold_deals(false) }
            if k == at { t.ack(); }
            t.pump(1);
        }
        t.x.wrong = 0;
        t.pump(6);
        end_of(&mut t, "acknowledged", format!("side {h}, {story}, list {behind} behind, deals {late} late, acknowledged at {at}"));
    } } } } }
}

/// A position that lived `alive` states while the list trails by `behind`, its exit placed
/// as soon as the app shows it. What is left then fills: does the lock take it off?
#[test]
fn listed_too_late() {
    for h in [1, -1] { for by in ["an own order", "an order at the terminal, own magic", "the last run's order"] { for behind in 0..=4usize { for alive in 0..=5usize { for lock in ["day", "loss"] {
        let dir = ScratchDir::new("s10c-10");
        let mut t = T::start(&dir, 0, loss_rules());
        assert!(t.place(OrderIntent::limit(side(h), d(2), d(10_000 - 10 * h)))); t.answer(); t.pump(1);
        assert!(t.place(OrderIntent::limit(side(h), d(1), d(10_000 - 900 * h)))); t.answer(); t.pump(2);
        if by == "the last run's order" { t.restart(true); t.pump(4); }
        let now = |t: &T| (t.x.net, t.x.position, t.x.average);
        let mut seen = vec![now(&t); behind];
        let mut placed = false;
        for k in 0..12usize {
            if k == 0 { if by == "an order at the terminal, own magic" { t.x.elsewhere(2 * h, "client", MAGIC) } else { t.x.fill(0, 9) } }
            if k == alive { t.x.elsewhere(-2 * h, "sl", MAGIC) }
            seen.push(now(&t));
            t.x.lag = (behind > 0).then(|| seen[k]);
            t.pump(1);
            if !placed && t.shown() == 2 * h { placed = t.stop(h, 2); t.answer(); }
        }
        t.x.lag = None;
        if lock == "day" { t.lock_day() } else { let at = t.a.lock_at(); t.lock.record_close(at, &lost(1_200)); }
        t.pump(12);
        let exits = t.x.queue.iter().filter(|o| t.exits.contains(&o.tag)).count();
        let entries = t.rests(false) - exits;
        let taken = outcome(&t);
        let far = t.x.queue.iter().position(|o| t.exits.contains(&o.tag)).or_else(|| t.x.queue.iter().position(|o| o.kind != "market"));
        let mut then = "nothing left".to_owned();
        if let Some(at) = far { let from = t.sent.len(); t.x.fill(at, 9); let opened = t.x.net; for _ in 0..10 { t.pump(1); t.x.fill_market(); } then = format!("it fills: {opened}, after 20 s {}, sent {:?}", t.x.net, t.sent[from..].iter().map(|s| s.text.clone()).collect::<Vec<_>>()); }
        println!("CASE too late | side {h}, {by}, list {behind} behind, alive {alive}, {lock} | {taken}, exits left {exits}, all left {}, blocked {} | exit placed {placed}; {then} || {}", exits + entries, usize::from(t.a.entry_block().is_some()), t.x.log.join(", "));
    } } } } }
}

/// Closed at the terminal and opened again while the deals trail, over a restart.
#[test]
fn deals_late_over_a_restart() {
    for h in [1, -1] { for before in 0..=3usize { for after in 0..=4usize { for closed_with in [0, MAGIC] {
        let dir = ScratchDir::new("s10c-11");
        let mut t = protected(&dir, h, Lock::Day, false, false);
        t.x.hold_deals(true);
        t.x.elsewhere(-2 * h, "client", closed_with);
        t.x.elsewhere(2 * h, "client", MAGIC);
        t.pump(before);
        t.restart(true);
        t.pump(after);
        t.x.hold_deals(false);
        t.pump(3);
        if t.a.entry_block().is_some() { t.ack(); t.pump(2); }
        let went = t.stop(h, 1); t.answer(); t.pump(2);
        end_of(&mut t, "over a restart", format!("side {h}, restarted {before} states after, deals read {after} states after that, closed with magic {closed_with}, stop went {went}"));
    } } } }
}

/// Around an acknowledgement: something happens at state 0, its deal and the list come late,
/// the trader acknowledges once or at every state, and then something else happens.
fn around(story: &str) {
    let late: Vec<(usize, usize)> = std::iter::once((0, 0)).chain((1..=8).flat_map(|n| [(n, 0), (0, n), (n, n)])).collect();
    let thens = ["real close", "wrong list for 4", "a wrong list with the close", "one more, then wrong", "one off, then wrong", "one more, then a real close"];
    let mut n = 0usize;
    for &(deal, list) in &late { for ack in 1..=10usize { for repeated in [false, true] { for wait in [0usize, 4, 5, 6, 10] { for then in thens {
        n += 1;
        let h = if (n + n / 6 + n / 30) % 2 == 0 { 1 } else { -1 };
        let dir = ScratchDir::new("s10c-12");
        let mut t = protected(&dir, h, Lock::Day, false, false);
        let mut seen = vec![(t.x.net, t.x.position, t.x.average); list];
        t.x.hold_deals(deal > 0);
        let at = ack + wait;
        let mut acks = 0;
        for k in 0..at + 14 {
            let steps: &[(usize, i64)] = match story {
                "nothing" => &[], "one off" => &[(0, -1)], "two added" => &[(0, 2)], "turned" => &[(0, -4)], "added and off" => &[(0, 2), (1, -2)],
                "closed" => &[(0, -2)], "closed and opened again" => &[(0, -2), (1, 2)], _ => &[(0, -1), (3, -1)],
            };
            for &(when, by) in steps { if when == k { t.x.elsewhere(by * h, "client", if by * h * t.x.net < 0 && by.abs() <= t.x.net.abs() { 0 } else { MAGIC }) } }
            if k >= deal { t.x.hold_deals(false) }
            if k == ack || repeated && k > ack { if t.ack_shown() { acks += 1 } }
            // A position without its exit gets one before the next thing happens.
            if k + 1 == at || k == at && wait == 0 {
                let (net, shown) = (t.x.net, t.shown());
                if net != 0 && shown.signum() == net.signum() && !t.x.queue.iter().any(|o| o.left.signum() == -net.signum()) { t.stop(shown.signum(), shown.abs()); t.answer(); }
            }
            let (net, sign) = (t.x.net, if t.x.net == 0 { h } else { t.x.net.signum() });
            if k == at {
                match then {
                    "real close" | "a wrong list with the close" if net != 0 => t.x.elsewhere(-net, "client", 0),
                    "one more, then wrong" | "one more, then a real close" => t.x.elsewhere(sign, "client", MAGIC),
                    "one off, then wrong" if net != 0 => t.x.elsewhere(-sign, "client", 0),
                    _ => {}
                }
            }
            if k == at + 1 && then == "one more, then a real close" && net != 0 { t.x.elsewhere(-net, "client", 0) }
            t.x.wrong = u8::from(match then {
                "wrong list for 4" | "a wrong list with the close" => (at..at + 4).contains(&k),
                "one more, then wrong" | "one off, then wrong" => (at + 1..at + 5).contains(&k),
                _ => false,
            });
            seen.push((t.x.net, t.x.position, t.x.average));
            t.x.lag = (list > 0).then(|| seen[k]);
            t.pump(1);
        }
        t.x.lag = None;
        t.pump(6);
        t.toasts.push(format!("{acks} acknowledged"));
        end_of(&mut t, "around", format!("{story}, {then} after {wait}, repeated {repeated}, deal {deal} late, list {list} behind, acknowledged at {ack}, side {h}"));
    } } } } }
}
#[test]
fn around_nothing() { around("nothing") }
#[test]
fn around_one_off() { around("one off") }
#[test]
fn around_two_added() { around("two added") }
#[test]
fn around_turned() { around("turned") }
#[test]
fn around_added_and_off() { around("added and off") }
#[test]
fn around_closed() { around("closed") }
#[test]
fn around_closed_and_opened_again() { around("closed and opened again") }
#[test]
fn around_closed_in_parts() { around("closed in parts") }

/// Two differences, each with a deal that comes late or never, the second one acknowledged
/// before the first has settled; then the rest goes in parts, or a wrong list comes.
fn twice(first: i64) {
    let lates = [Some(0), Some(2), Some(4), Some(8), None];
    let name = |late: Option<usize>| late.map_or("never".to_owned(), |late| format!("{late} late"));
    let thens = ["real close", "wrong list for 4", "one off, then wrong", "a wrong list with the close", "off one by one", "off one by one, a wrong list after each", "wrong from the first acknowledgement for 3, then one off"];
    let mut n = 0usize;
    for late1 in lates { for second in [0i64, 1, -1, 2] { for late2 in lates { for gap in [1usize, 3, 6] { for list in [0usize, 2, 5] { for wait in [0usize, 4, 5, 6, 10] { for then in thens {
        if second == 0 && (late2 != Some(0) || gap != 1) { continue }
        n += 1;
        let h = if (n + n / 7 + n / 35) % 2 == 0 { 1 } else { -1 };
        let dir = ScratchDir::new("s10c-13");
        let mut t = T::start(&dir, 3 * h, LockRules::default());
        assert!(t.stop(h, 3)); t.answer(); t.pump(3); t.lock_day(); t.pump(1);
        let mut seen = vec![(t.x.net, t.x.position, t.x.average); list];
        let magic = |by: i64| if by < 0 { 0 } else { MAGIC };
        let (mut acked, mut told, mut wrong_for) = (Vec::<usize>::new(), 0usize, 0usize);
        let mut at = usize::MAX;
        let mut k = 0;
        while k < 60 && (at == usize::MAX || k < at + 14) {
            if k == 0 { t.x.next_deal_late(late1); t.x.elsewhere(first * h, "client", magic(first)); }
            // The second one happens while the first is acknowledged but not settled.
            let after = acked.first().map_or(12, |ack| ack + gap);
            if second != 0 && told == 0 && k >= after { told = k.max(1); t.x.next_deal_late(late2); t.x.elsewhere(second * h, "client", magic(second)); }
            if t.ack_shown() { acked.push(k); if acked.len() == 1 && then.starts_with("wrong from") { wrong_for = 3 } }
            let happened = if second == 0 { acked.first().copied().or((k > 12).then_some(12)) } else { (told > 0).then(|| acked.iter().find(|a| **a >= told + 1).copied().or((k > told + 12).then_some(told + 12))).flatten() };
            if at == usize::MAX && let Some(from) = happened { at = from + wait; if at < k { at = k } }
            if at != usize::MAX && k >= at {
                let (net, step) = (t.x.net, k - at);
                match then {
                    "real close" if step == 0 && net != 0 => t.x.elsewhere(-net, "client", 0),
                    "wrong list for 4" if step == 0 => wrong_for = 4,
                    "one off, then wrong" => { if step == 0 && net != 0 { t.x.elsewhere(-net.signum(), "client", 0) } if step == 1 { wrong_for = 4 } }
                    "a wrong list with the close" if step == 0 => { wrong_for = 4; if net != 0 { t.x.elsewhere(-net, "client", 0) } }
                    "off one by one" if step % 2 == 0 && net != 0 => t.x.elsewhere(-net.signum(), "client", 0),
                    "off one by one, a wrong list after each" => { if step % 3 == 0 && net != 0 { t.x.elsewhere(-net.signum(), "client", 0) } if step % 3 == 1 { wrong_for = 1 } }
                    "wrong from the first acknowledgement for 3, then one off" if step == 0 && net != 0 => t.x.elsewhere(-net.signum(), "client", 0),
                    _ => {}
                }
            }
            t.x.wrong = u8::from(wrong_for > 0);
            wrong_for = wrong_for.saturating_sub(1);
            seen.push((t.x.net, t.x.position, t.x.average));
            t.x.lag = (list > 0).then(|| seen[k]);
            t.pump(1);
            k += 1;
        }
        t.x.wrong = 0;
        t.x.lag = None;
        t.pump(6);
        let count = acked.len();
        t.toasts.push(format!("{count} acknowledged"));
        end_of(&mut t, "twice", format!("{first:+} {}, then {second:+} {} {gap} after its acknowledgement, {then} after {wait}, list {list} behind, side {h}", name(late1), name(late2)));
    } } } } } } }
}
#[test]
fn twice_one_off() { twice(-1) }
#[test]
fn twice_one_added() { twice(1) }
#[test]
fn twice_two_off() { twice(-2) }
#[test]
fn twice_turned() { twice(-5) }

/// The first state after a break carries deals its list does not show yet: the app takes them
/// as history. The list then differs, and the trader acknowledges it.
fn hidden(broken: &str) {
    let events: [(&str, &[i64]); 7] = [("-1", &[-1]), ("+1", &[1]), ("-2", &[-2]), ("-3", &[-3]), ("-5", &[-5]), ("-1+1", &[-1, 1]), ("+1-2", &[1, -2])];
    let thens = ["real close", "wrong list for 4", "one off, then wrong", "a wrong list with the close", "off one by one", "off one by one, a wrong list after each"];
    let mut n = 0usize;
    for (event, steps) in events { for list in [1usize, 2, 3, 5, 8] { for (second, late) in [(0i64, 0usize), (-1, 0), (-1, 3), (1, 0), (1, 3)] { for wait in [0usize, 4, 5, 6, 10] { for then in thens {
        n += 1;
        let h = if (n + n / 6 + n / 30) % 2 == 0 { 1 } else { -1 };
        let dir = ScratchDir::new("s10c-14");
        let mut t = T::start(&dir, 3 * h, LockRules::default());
        if broken != "restart" { assert!(t.stop(h, 3)); t.answer(); t.pump(3); }
        t.lock_day(); t.pump(1);
        let mut seen = vec![(t.x.net, t.x.position, t.x.average); list];
        t.x.lag = Some(seen[0]);
        for by in steps { t.x.elsewhere(by * h, "client", if *by < 0 && by.abs() <= t.x.net.abs() { 0 } else { MAGIC }); }
        match broken { "restart" => t.restart(true), "new bridge" => t.drop_link(false, 500), "same bridge" => t.drop_link(true, 500), _ => { t.x.logged_out = true; t.pump(1); t.x.logged_out = false; } }
        let (mut acked, mut wrong_for, mut at, mut told) = (Vec::<usize>::new(), 0usize, usize::MAX, usize::MAX);
        let mut k = 0;
        while k < 60 && (at == usize::MAX || k < at + 14) {
            if t.ack_shown() { acked.push(k); }
            let (net, shown) = (t.x.net, t.shown());
            if net != 0 && shown.signum() == net.signum() && t.a.entry_block().is_none() && k < at.saturating_add(1) && !t.x.queue.iter().any(|o| o.left.signum() == -net.signum()) { t.stop(shown.signum(), shown.abs()); t.answer(); }
            if second != 0 && told == usize::MAX && (acked.len() == 1 || k > list + 6) { told = k; if late > 0 { t.x.hold_deals(true) } t.x.elsewhere(second * h, "client", if second < 0 { 0 } else { MAGIC }); }
            if late > 0 && told != usize::MAX && k == told + late { t.x.hold_deals(false) }
            let since = if second == 0 { acked.first().copied().or((k > list + 6).then_some(k)) } else { (told != usize::MAX).then(|| acked.iter().find(|a| **a > told).copied().or((k > told + list + 6).then_some(k))).flatten() };
            if at == usize::MAX && let Some(from) = since { at = (from + wait).max(k) }
            if at != usize::MAX && k >= at {
                let (net, step) = (t.x.net, k - at);
                match then {
                    "real close" if step == 0 && net != 0 => t.x.elsewhere(-net, "client", 0),
                    "wrong list for 4" if step == 0 => wrong_for = 4,
                    "one off, then wrong" => { if step == 0 && net != 0 { t.x.elsewhere(-net.signum(), "client", 0) } if step == 1 { wrong_for = 4 } }
                    "a wrong list with the close" if step == 0 => { wrong_for = 4; if net != 0 { t.x.elsewhere(-net, "client", 0) } }
                    "off one by one" if step % 2 == 0 && net != 0 => t.x.elsewhere(-net.signum(), "client", 0),
                    "off one by one, a wrong list after each" => { if step % 3 == 0 && net != 0 { t.x.elsewhere(-net.signum(), "client", 0) } if step % 3 == 1 { wrong_for = 1 } }
                    _ => {}
                }
            }
            t.x.wrong = u8::from(wrong_for > 0);
            wrong_for = wrong_for.saturating_sub(1);
            seen.push((t.x.net, t.x.position, t.x.average));
            t.x.lag = Some(seen[k]);
            t.pump(1);
            k += 1;
        }
        t.x.wrong = 0; t.x.lag = None; t.x.hold_deals(false);
        t.pump(6);
        let count = acked.len();
        t.toasts.push(format!("{count} acknowledged"));
        end_of(&mut t, "hidden", format!("{event} hidden at a {broken}, then {second:+} {late} late after its acknowledgement, {then} after {wait}, list {list} behind, side {h}"));
    } } } } }
}
#[test]
fn hidden_restart() { hidden("restart") }
#[test]
fn hidden_new_bridge() { hidden("new bridge") }
#[test]
fn hidden_same_bridge() { hidden("same bridge") }
#[test]
fn hidden_log_in() { hidden("log-in") }

/// 5. Random sequences.
fn random(part: u64) {
    let sessions: u64 = std::env::var("SESSIONS").ok().map_or(20_000, |s| s.parse().unwrap());
    sequences(part, (part * sessions + 1..=(part + 1) * sessions).collect(), part >= 4, false);
}
fn sequences(part: u64, seeds: Vec<u64>, more: bool, trace: bool) {
    let mut count = BTreeMap::<String, usize>::new();
    let mut found = BTreeMap::<String, (usize, String)>::new();
    for seed in seeds {
        let mut kinds = BTreeSet::<String>::new();
        let mut r = R(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..5 { r.n(2); }
        let dir = ScratchDir::new("s10c-r");
        let h0 = if r.one_in(2) { 1 } else { -1 };
        let start = if more { r.n(3) * h0 } else { (1 + r.n(4)) * h0 };
        let of = [Lock::Day, Lock::Day, Lock::Stop, Lock::Size][r.n(4) as usize];
        let late_deals = seed % 2 == 1;
        let mut t = T::start(&dir, start, rules(of));
        let mut log = vec![format!("hold {start}, {of:?}")];
        let (mut locked, mut seen) = (false, 0usize);
        macro_rules! hit { ($k:expr) => { *count.entry($k.to_string()).or_default() += 1 } }
        macro_rules! judge { () => {
            for s in t.sent[seen..].to_vec() {
                if !s.auto_cancel() { continue }
                if s.wrong() {
                    let kind = if s.unseen { "RACE: opened or turned after the last state" } else if s.told == 0 { "KNOWN GAP: the deals told say closed, a new position's deal is late" } else if s.told.signum() != s.net.signum() { "GAP: the deals told say the other side" } else { "VIOLATION" };
                    kinds.insert(format!("taken {}", kind.split(':').next().unwrap()));
                    let e = found.entry(format!("{kind} (wrong list {}, lag {})", t.x.wrong > 0, t.x.lag.is_some())).or_insert((0, String::new()));
                    e.0 += 1;
                    let l = format!("seed {seed}: {}; then cancelled {} with {} open, told {} || {}", log.join("; "), s.left, s.net, s.told, t.x.log.join(", "));
                    if e.1.is_empty() || l.len() < e.1.len() { e.1 = l }
                } else if s.net == 0 { hit!("cancels sent with nothing open") } else { hit!("cancels sent with a position on the order's own side") }
            }
            seen = t.sent.len();
        } }
        for _ in 0..(6 + r.n(18)) {
            let (net, shown) = (t.x.net, t.shown());
            match r.n(if more { 31 } else { 26 }) {
                0..=2 if shown != 0 => {
                    let (h, q) = (shown.signum(), 1 + r.n(shown.unsigned_abs()));
                    let stop = !r.one_in(3);
                    let went = if stop { t.stop(h, q) } else { t.target(h, q) };
                    log.push(format!("{} {q} against {shown} went {went}", if stop { "stop" } else { "target" }));
                    if went { hit!("exits placed") }
                    if r.one_in(2) { t.answer() }
                }
                3 => {
                    let (s, q) = (if r.one_in(2) { 1 } else { -1 }, 1 + r.n(3));
                    let went = if r.one_in(2) { t.place(OrderIntent::market(side(s), d(q))) } else { t.place(OrderIntent::limit(side(s), d(q), d(10_000 - 30 * s))) };
                    log.push(format!("order {} went {went}", s * q));
                    if went { hit!("other orders by hand") }
                    if r.one_in(2) { t.answer() }
                }
                4 => { let q = 1 + r.n(3); let all = r.one_in(2); if all { t.hand(|a| a.close_position()); } else { t.hand(|a| a.close_half(d(q))); } log.push(format!("close {}", if all { 0 } else { q })); t.answer(); hit!("closes by hand") }
                5 if r.one_in(3) => { t.sweeping = true; t.hand(|a| a.flatten_by_hand()); log.push("flatten".into()); t.answer(); hit!("flattens by hand") }
                6 if r.one_in(2) => { if let Some(id) = t.a.working_orders().first().map(|o| o.id) { t.cancel(id); log.push("cancel".into()); t.answer(); hit!("cancels by hand") } }
                7..=9 => { let k = 1 + r.n(4) as usize; log.push(format!("{k} states")); for _ in 0..k { count_state(&t, &mut count); t.pump(1); } }
                10..=12 => {
                    let wrong = if r.one_in(4) { 2 } else { 1 };
                    t.x.wrong = if t.x.wrong > 0 && r.one_in(2) { 0 } else { wrong };
                    let k = [1, 1, 2, 3, 5, 8][r.n(6) as usize];
                    log.push(format!("list wrong {} for {k}", t.x.wrong));
                    for _ in 0..k { count_state(&t, &mut count); t.pump(1); }
                    if r.one_in(2) { t.x.wrong = 0; log.push("right again".into()) }
                }
                13 if late_deals => { t.x.hold_deals(!t.x.withhold); log.push(format!("deals late {}", t.x.withhold)); hit!("deals withheld or let go") }
                14 if !t.x.queue.is_empty() => { let at = r.n(t.x.queue.len() as u64) as usize; let most = 1 + r.n(4); if t.x.queue[at].kind != "market" { hit!("resting orders filled, some in part") } t.x.fill(at, most); log.push(format!("order #{at} fills up to {most}: {net} to {}", t.x.net)) }
                15 | 16 => { t.x.fill_market(); log.push(format!("market fills: {net} to {}", t.x.net)) }
                17 if net != 0 => { let q = 1 + r.n(net.unsigned_abs()); let magic = if r.one_in(2) { 0 } else { MAGIC }; t.x.elsewhere(-net.signum() * q, "client", magic); log.push(format!("terminal takes off {q} magic {magic}")); hit!(if q == net.abs() { "closed at the terminal" } else { "reduced at the terminal" }) }
                18 => { let q = 1 + r.n(3); let s = if net == 0 { h0 } else { net.signum() }; t.x.elsewhere(s * q, "client", if net == 0 || r.one_in(2) { MAGIC } else { 0 }); log.push(format!("terminal adds {}: {net} to {}", s * q, t.x.net)); hit!(if net == 0 { "opened at the terminal" } else { "added at the terminal" }) }
                19 if net != 0 && r.one_in(2) => { t.x.elsewhere(-2 * net, "client", MAGIC); log.push(format!("terminal turns {net}")); hit!("turned at the terminal") }
                20 if net != 0 => { t.x.elsewhere(-net, if r.one_in(2) { "sl" } else { "tp" }, MAGIC); log.push("protective stop or target".into()); hit!("closed by a protective stop or target") }
                21 => {
                    let (same, ms) = (r.one_in(2), 500 * (1 + r.n(20)));
                    if t.x.wrong > 0 { hit!("reconnects into a wrong list") }
                    t.drop_link(same, ms); log.push(format!("link back after {ms} ms, same bridge {same}")); hit!("reconnects");
                    let k = r.n(4) as usize; t.pump(k); log.push(format!("{k} states"));
                }
                22 => {
                    if r.one_in(3) { t.x.other_login = true; t.pump(1 + r.n(3) as usize); t.x.other_login = false; log.push("another login and back".into()); hit!("another login") }
                    else { t.x.logged_out = true; t.pump(1 + r.n(3) as usize); t.x.logged_out = false; log.push("logged out and in".into()); hit!("log-outs") }
                    if t.x.wrong > 0 { hit!("log-ins into a wrong list") }
                    let k = r.n(4) as usize; t.pump(k); log.push(format!("{k} states"));
                }
                23 if r.one_in(4) => { t.restart(r.one_in(2)); seen = seen.min(t.sent.len()); t.pump(2); log.push("restart".into()); hit!("restarts") }
                24 => if r.one_in(2) { if t.ack() { log.push("acknowledged".into()); hit!("mismatches acknowledged") } } else if !locked { t.lock_day(); locked = true; log.push("lock the day".into()) },
                26 | 27 => {
                    // Opened and closed, or closed and opened, between two states.
                    let (magic, twice) = (if r.one_in(2) { 0 } else { MAGIC }, r.one_in(2));
                    if net != 0 { t.x.elsewhere(-net, "client", magic); }
                    let q = 1 + r.n(3);
                    t.x.elsewhere(h0 * q, "client", MAGIC);
                    if net == 0 || twice { t.x.elsewhere(-h0 * q, if magic == 0 { "client" } else { "sl" }, magic); }
                    log.push(format!("unseen at the terminal: {net} to {}, off with magic {magic}", t.x.net)); hit!("opened and closed unseen");
                }
                28 if net == 0 => {
                    let order = t.x.next_order();
                    t.x.elsewhere_part(order, h0);
                    let between = r.n(4);
                    match between { 0 => t.pump(1), 1 => { t.x.wrong = 1; t.restart(true); t.pump(1) } 2 => { t.x.wrong = 1; t.x.logged_out = true; t.pump(1); t.x.logged_out = false; t.pump(1) } _ => {} }
                    seen = seen.min(t.sent.len());
                    t.x.elsewhere_part(order, h0);
                    log.push(format!("one order of the terminal's opens 1, then ({}) 1 more", ["a state", "restart, list wrong", "log-in, list wrong", "nothing"][between as usize])); hit!("opened in parts");
                }
                29 => {
                    // An own resting entry fills and is taken off, unseen.
                    let at = t.x.queue.iter().position(|o| o.kind != "market" && o.left.signum() == if net == 0 { h0 } else { net.signum() });
                    if let Some(at) = at {
                        let most = 1 + r.n(3);
                        t.x.fill(at, most);
                        let off = if r.one_in(2) { t.x.net } else { t.x.net.signum() };
                        if off != 0 { t.x.elsewhere(-off, if r.one_in(2) { "sl" } else { "client" }, if r.one_in(2) { 0 } else { MAGIC }); }
                        log.push(format!("entry fills up to {most} and {off} go off unseen: {net} to {}", t.x.net)); hit!("entries filled and taken off unseen");
                    }
                }
                30 => {
                    t.x.wrong = 1;
                    let how = r.n(3);
                    match how { 0 => t.restart(r.one_in(2)), 1 => { t.x.logged_out = true; t.pump(1); t.x.logged_out = false } _ => t.drop_link(r.one_in(2), 1_000) }
                    seen = seen.min(t.sent.len());
                    let k = r.n(4) as usize; t.pump(k);
                    log.push(format!("{} into a wrong list, {k} states", ["restart", "log-in", "link back"][how as usize])); hit!("back into a wrong first list");
                }
                _ => {
                    let was = (t.x.net, t.x.position, t.x.average);
                    let q = 1 + r.n(3);
                    if net != 0 { t.x.elsewhere(-net.signum() * q.min(net.abs()), "client", 0) } else { t.x.elsewhere(h0 * q, "client", MAGIC) }
                    t.x.lag = Some(was);
                    let k = 1 + r.n(4) as usize; t.pump(k); t.x.lag = None;
                    log.push(format!("terminal {net} to {}, list {k} states behind", t.x.net)); hit!("list behind its deals");
                }
            }
            // A trader who acknowledges whatever he is shown.
            if seed > 120_000 && r.one_in(3) && t.ack_shown() { log.push("acknowledged".into()); hit!("mismatches acknowledged"); let k = r.n(9) as usize; t.pump(k); log.push(format!("{k} states")); }
            judge!();
            if trace { println!("TRACE {seed} {}: open {} told {} shown {} blocked {} rests {:?} works {} sent {:?}", log.last().map_or("-", |l| l.as_str()), t.x.net, t.x.told_net(), t.shown(), t.a.entry_block().is_some(), t.x.queue.iter().map(|o| o.left).collect::<Vec<_>>(), t.a.working_orders().len(), t.sent.iter().rev().take(3).map(|s| (s.text.clone(), s.pressed || s.hand)).collect::<Vec<_>>()); }
        }
        // Everything settles, then the position is truly closed.
        t.x.wrong = 0; t.x.hold_deals(false); t.x.lag = None;
        log.push("settle".into());
        for _ in 0..8 { t.pump(1); t.x.fill_market(); }
        judge!();
        t.lock_day();
        for _ in 0..3 { t.ack(); t.pump(2); }
        if t.x.net != 0 { t.x.elsewhere(-t.x.net, "client", 0); hit!("sessions that ended with a real close"); }
        for _ in 0..14 { t.pump(1); t.x.fill_market(); }
        judge!();
        t.silent_exit(&format!("seed {seed} {}", log.join("; ")));
        let left: Vec<_> = t.x.queue.iter().filter(|o| t.exits.contains(&o.tag)).cloned().collect();
        let mut end = Vec::new();
        if t.x.net != 0 { end.push(format!("OPEN AT THE END")) }
        if !left.is_empty() { {
            let text = log.join("; ");
            let why = if text.contains("another login") { "NOT WATCHED since another login: exit left" } else if text.contains("list wrong 2") && (text.contains("logged") || text.contains("link back")) { "NOT WATCHED since a log-in that listed no order either: exit left" } else if text.contains("acknowledged") { "ACKNOWLEDGED EARLIER, EXIT LEFT AFTER A REAL CLOSE" } else { "EXIT LEFT AFTER A REAL CLOSE" };
            kinds.insert("left".into());
            end.push(format!("{why}, blocked {}, shown by the app {}", t.a.entry_block().is_some(), t.a.working_orders().len() > 0))
        } }
        if t.shown() != t.x.net { end.push("SHOWN WRONG AT THE END".into()) }
        for k in end {
            let e = found.entry(k).or_insert((0, String::new()));
            e.0 += 1;
            let l = format!("seed {seed}: {} || {} || left {left:?} || {:?}", log.join("; "), t.x.log.join(", "), t.toasts.last());
            if e.1.is_empty() || l.len() < e.1.len() { e.1 = l }
        }
        if !kinds.is_empty() || trace {
            if !trace && kinds.contains("taken VIOLATION") && std::env::var("OLD").is_err() { sequences(8, vec![seed], more, true); }
            println!("SEED {seed} {}", kinds.iter().cloned().collect::<Vec<_>>().join(", "));
            println!("LOG {seed} {} || exchange: {} || left {:?} blocked {} works {} || told {:?}", log.join("; "), t.x.log.join(", "), left.iter().map(|o| (o.ticket, o.left)).collect::<Vec<_>>(), t.a.entry_block().is_some(), t.a.working_orders().len(), t.toasts.last());
        }
        let said = t.told(STAYS);
        if said > 0 { *count.entry("times the trader was told that an exit stays".into()).or_default() += said }
        hit!("sessions");
    }
    for (k, v) in &count { println!("COUNT {part} {k}: {v}"); }
    for (k, (c, l)) in &found { println!("FOUND {part} {c}x {k}\n    {l}"); }
    let bad: usize = found.iter().filter(|(k, _)| !k.contains("KNOWN GAP") && !k.contains("RACE") && !k.contains("NOT WATCHED")).map(|(_, (c, _))| *c).sum();
    println!("RESULT random {part}: {bad} failures");
}
fn count_state(t: &T, count: &mut BTreeMap<String, usize>) {
    let exit = t.x.net != 0 && t.x.queue.iter().any(|o| o.kind != "market" && o.left.signum() == -t.x.net.signum());
    if exit && t.x.wrong > 0 {
        *count.entry("states with a wrong list while an exit rests on an open position".into()).or_default() += 1;
        if t.x.told_net() != t.x.net { *count.entry("such states with a deal late too".into()).or_default() += 1 }
    }
}
#[test]
fn random_0() { random(0) }
#[test]
fn random_1() { random(1) }
#[test]
fn random_2() { random(2) }
#[test]
fn random_3() { random(3) }
#[test]
fn random_4() { random(4) }
#[test]
fn random_5() { random(5) }
#[test]
fn random_6() { random(6) }
#[test]
fn random_7() { random(7) }
/// Named seeds of the first generator, step by step.
#[test]
fn named() {
    let Ok(seeds) = std::env::var("SEEDS") else { return };
    sequences(9, seeds.split(',').map(|s| s.parse().unwrap()).collect(), false, true);
    sequences(9, vec![113_980], true, true);
}
