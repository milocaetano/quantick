#![allow(warnings)]
#![allow(
    clippy::all,
    clippy::pedantic,
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Random orders on a locked, open or warned day, through the account and the
//! simulator or the real adapter over a failing exchange: one line a step, run
//! on the old and the new code and compared; on the new code also an oracle.
//! Needs s04/exchange.rs (tester_exchange.rs) and the dev-dependencies of setup.sh.
#[path = "s04/exchange.rs"]
mod exchange;
use exchange::*;
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::*;
use quantick_trading::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
quantick_test_support::scratch!();
const NEW: bool = true;
fn nolock() -> i64 {
    std::env::var("NOLOCK").map_or(0, |v| v.parse().unwrap())
}
fn env(name: &str, or: i64) -> i64 {
    std::env::var(name).map_or(or, |v| v.parse().unwrap())
}
fn d(v: i64) -> Decimal {
    Decimal::from(v)
}
fn side(s: i64) -> Side {
    if s > 0 { Side::Buy } else { Side::Sell }
}
fn sg(s: Side) -> i64 {
    if s == Side::Buy { 1 } else { -1 }
}
struct R(u64);
impl R {
    fn n(&mut self, k: u64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % k) as i64
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum A {
    Close,
    Part(i64),
    Flatten,
    Market(i64),
    Limit(i64, i64),
    Stop(i64, i64),
    FlatOnly(i64),
    Ladder(i64),
    Move(usize, i64),
    Cancel(usize),
    Bracket(i64),
    Lock,
    Print(i64),
    Pump,
    Fill(usize, i64),
    Drop(usize),
    Torn(usize, i64, bool),
    Taken,
    Hand(i64),
    Link(bool),
    Refuse,
    NoCancel,
    Hold(usize),
    Out(bool),
    Blind(i64),
}
struct T {
    a: PaperAccount,
    lock: LockHandle,
    x: Option<Exchange>,
    now: i64,
    n: u64,
    mark: i64,
}
impl T {
    fn new(dir: &ScratchDir, net: i64, broker: bool, warn: bool) -> Self {
        let now = 1_800_000_000_000;
        let mut rules = LockRules {
            mode: if warn {
                LockMode::Warn
            } else {
                LockMode::Refuse
            },
            ..LockRules::default()
        };
        match env("RULES", 0) {
            1 => {
                rules.stop.enabled = true;
                rules.stop.max_points_per_contract = d(10);
            }
            2 => {
                rules.max_size.enabled = true;
                rules.max_size.contracts = d(2);
            }
            _ => {}
        }
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let mut a = PaperAccount::with_trades_dir(dir.path().join("paper"));
        a.set_symbol(SYMBOL);
        if nolock() != 2 {
            a.set_trading_lock(lock.clone());
            a.set_lock_asset("WIN");
        }
        let mut x = None;
        if broker {
            let (link, bridge) = FakeBridge::new();
            let v = Mt5Venue::new(
                BrokerConfig {
                    symbol: SYMBOL.into(),
                    magic: MAGIC,
                    deviation_points: 10,
                    session_tag: "s1".into(),
                },
                Box::new(link),
            );
            bridge.connect("bridge-1");
            a.attach_broker(Box::new(v));
            x = Some(Exchange::new(bridge, net, "demo"));
        }
        a.seed(&Trade {
            agg_id: 1,
            timestamp_ms: now,
            price: d(10_000),
            quantity: d(1),
            side: Side::Buy,
        });
        let mut t = Self {
            a,
            lock,
            x,
            now,
            n: 1,
            mark: 10_000,
        };
        t.poll();
        for _ in 0..4 {
            t.pump(100)
        }
        if !broker {
            let real = t.a.trading_lock().cloned();
            if let Some(l) = &real {
                let free = LockHandle::new(TradingLock::new(LockRules::default(), None));
                free.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
                t.a.set_trading_lock(free);
                let _ = l;
            }
            t.a.place_intent(OrderIntent::market(side(net), d(net.abs())));
            t.print(10_000);
        }
        if !broker && nolock() != 2 {
            t.a.set_trading_lock(t.lock.clone());
            t.a.set_lock_asset("WIN");
        }
        assert_eq!(t.shown(), net);
        t
    }
    fn poll(&mut self) {
        if let Some(x) = &mut self.x {
            x.now = self.now;
        }
        self.a.poll_broker(self.now);
    }
    fn pump(&mut self, ms: i64) {
        self.now += ms;
        if let Some(x) = &mut self.x {
            x.now = self.now;
            x.accept();
            x.state();
            self.poll();
        }
    }
    fn print(&mut self, p: i64) {
        self.n += 1;
        self.now += 10;
        self.mark = p;
        self.a.on_trade(&Trade {
            agg_id: self.n,
            timestamp_ms: self.now,
            price: d(p),
            quantity: d(1),
            side: Side::Buy,
        });
        self.poll();
    }
    fn shown(&self) -> i64 {
        self.a
            .position_summary()
            .map_or(0, |o| o.quantity.to_i64().unwrap() * sg(o.side))
    }
}
fn ev(e: Vec<VenueEvent>) -> String {
    e.iter()
        .map(|e| match e {
            VenueEvent::Rejected(r) => format!("NO {r}"),
            VenueEvent::Placed(o) => format!("PLACED {}", o.id),
            e => format!("{e:?}").chars().take(50).collect(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}
fn pick(r: &mut R, broker: bool, net: i64) -> A {
    let q = 1 + r.n(5);
    let s = if r.n(2) == 0 { q } else { -q };
    let against = if net == 0 { s } else { -net.signum() * q };
    let off = 1 + r.n(6);
    let i = r.n(5) as usize;
    match r.n(if broker { 34 } else { 24 }) {
        0..=1 => A::Close,
        2..=4 => A::Part(1 + r.n(3)),
        5 => {
            if r.n(3) == 0 {
                A::Flatten
            } else {
                A::Pump
            }
        }
        6 => A::Market(against),
        7..=8 => A::Limit(against, off),
        9..=10 => A::Stop(against, off),
        11 => A::Limit(s, off),
        12 => A::Market(s),
        13 => A::FlatOnly(against),
        14 => A::Ladder(s),
        15 => A::Move(i, off),
        16 => A::Cancel(i),
        17 => A::Bracket(off),
        18 => A::Lock,
        19..=23 => {
            if broker {
                A::Pump
            } else {
                A::Print(10_000 + r.n(17) - 8)
            }
        }
        24..=27 => A::Fill(i, q),
        28 => A::Drop(i),
        29..=30 => A::Torn(i, q, r.n(2) == 0),
        31 => A::Taken,
        32 => match r.n(4) {
            0 => A::Hand(s),
            1 => A::Link(true),
            2 => A::Link(false),
            _ => A::Refuse,
        },
        _ => match r.n(5) {
            0 => A::NoCancel,
            1 => A::Hold(r.n(2) as usize),
            2 => A::Out(true),
            3 => A::Out(false),
            _ => A::Blind(1 + r.n(2)),
        },
    }
}
#[test]
fn trace() {
    let mut out = String::new();
    let mut bad: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let runs: u64 = std::env::var("RUNS")
        .ok()
        .map_or(6000, |s| s.parse().unwrap());
    let base: u64 = std::env::var("SEED").ok().map_or(0, |s| s.parse().unwrap());
    for seed in base + 1..=base + runs {
        for broker in [true, false] {
            let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
            for _ in 0..5 {
                r.n(2);
            }
            let warn = r.n(4) == 0;
            let h = if r.n(2) == 0 { 1 } else { -1 };
            let net = (1 + r.n(5)) * h;
            let dir = ScratchDir::new("reduce-diff");
            let mut t = T::new(&dir, net, broker, warn);
            if let Some(x) = &mut t.x {
                x.comments = [Comments::NoField, Comments::Kept][r.n(2) as usize];
            }
            let mut locked = r.n(4) != 0 && nolock() == 0;
            if locked {
                t.lock.lock_now(t.a.lock_at()).unwrap();
            }
            writeln!(
                out,
                "# {seed} {broker} {} net {net}",
                if warn { "warn" } else { "refuse" }
            )
            .unwrap();
            let mut log = vec![format!(
                "broker {broker} warn {warn} locked {locked} net {net}"
            )];
            // By ticket at the broker, by id on the simulator: orders that went only because they reduce.
            let mut reductions = BTreeSet::<OrderId>::new();
            let mut entries = BTreeSet::<OrderId>::new();
            let mut asked = BTreeSet::<OrderId>::new();
            let mut login = false;
            for step in 0..(6 + r.n(20)) {
                let a = pick(&mut r, broker, t.shown());
                let (sh, was_locked) = (t.shown(), locked);
                let orders: Vec<Order> =
                    t.a.working_orders()
                        .iter()
                        .filter(|o| !o.is_protective())
                        .cloned()
                        .collect();
                let (mut said, mut own_cancel) = (String::new(), false);
                let mark = t.mark;
                let mut placed: Option<OrderIntent> = None;
                match a {
                    A::Close => said = ev(t.a.close_position()),
                    A::Flatten => {
                        own_cancel = true;
                        asked.extend(orders.iter().map(|o| o.id));
                        said = ev(t.a.flatten())
                    }
                    A::Part(q) => {
                        let e = t.a.dispatch(Command::ClosePartial { quantity: d(q) });
                        t.a.handle_events(e.clone());
                        said = ev(e)
                    }
                    A::Market(q) => placed = Some(OrderIntent::market(side(q), d(q.abs()))),
                    A::Limit(q, o) => {
                        placed = Some(OrderIntent::limit(
                            side(q),
                            d(q.abs()),
                            d(mark - q.signum() * o),
                        ))
                    }
                    A::Stop(q, o) => {
                        placed = Some(OrderIntent::stop(
                            side(q),
                            d(q.abs()),
                            d(mark + q.signum() * o),
                        ))
                    }
                    A::FlatOnly(q) => {
                        placed = Some(
                            OrderIntent::limit(side(q), d(q.abs()), d(mark - q.signum() * 3))
                                .only_when_flat(),
                        )
                    }
                    A::Ladder(q) => {
                        let p = |s, g| ExitPart {
                            quantity: Some(d(q.abs())),
                            stop_loss: Some(d(mark - q.signum() * s)),
                            take_profit: Some(d(mark + q.signum() * g)),
                        };
                        placed = Some(
                            OrderIntent::market(side(q), d(q.abs() * 2))
                                .with_bracket(Bracket::ladder(&[p(3, 3), p(5, 6)]).unwrap()),
                        )
                    }
                    A::Move(i, o) if !orders.is_empty() => {
                        let w = &orders[i % orders.len()];
                        let grew = sh * sg(w.side) >= 0 || w.quantity > d(sh.abs());
                        let s = sg(w.side) * if w.kind == EntryKind::Limit { -1 } else { 1 };
                        said = ev(t.a.amend_order_price(w.id, d(mark + s * o)));
                        if said.starts_with("Updated") {
                            if grew {
                                reductions.remove(&w.id);
                                entries.insert(w.id);
                            } else if !w.flat_only {
                                entries.remove(&w.id);
                                reductions.insert(w.id);
                            }
                        }
                    }
                    A::Cancel(i) if !orders.is_empty() => {
                        own_cancel = true;
                        asked.insert(orders[i % orders.len()].id);
                        said = ev(t.a.cancel_order(orders[i % orders.len()].id))
                    }
                    A::Bracket(o) => {
                        said =
                            t.a.set_position_bracket(Some(d(mark - sh.signum() * o)), None)
                                .map_or("LOCK".into(), ev)
                    }
                    A::Lock if nolock() != 0 => {}
                    A::Lock => {
                        t.lock.lock_now(t.a.lock_at()).unwrap();
                        locked = true
                    }
                    A::Print(p) => t.print(p),
                    A::Pump => t.pump(100),
                    A::Move(..) | A::Cancel(_) => {}
                    _ => {
                        let now = t.now + 100;
                        let x = t.x.as_mut().unwrap();
                        let n = x.queue.len();
                        match a {
                            A::Fill(i, m) if n > 0 => x.fill(i % n, m),
                            A::Drop(i) if n > 0 => x.drop_rest(i % n),
                            A::Taken => x.stop(),
                            A::Hand(q) => x.by_hand(q),
                            A::Out(b) => {
                                let back = x.logged_out && !b;
                                x.logged_out = b;
                                x.now = now;
                                if back && n % 2 == 0 {
                                    x.blind_state()
                                } else {
                                    x.state()
                                }
                                t.now = now;
                                t.poll()
                            }
                            A::Blind(k)
                                if env("BLIND", 1) == 1 || env("BLIND", 1) == 2 && login =>
                            {
                                for _ in 0..k {
                                    t.now += 100;
                                    let x = t.x.as_mut().unwrap();
                                    x.now = t.now;
                                    x.blind_state();
                                    t.poll();
                                }
                            }
                            A::Refuse => x.answers.push_back(exchange::Answer::Refuse),
                            A::NoCancel => {
                                x.cancel_code = if x.cancel_code.is_some() {
                                    None
                                } else {
                                    Some(10018)
                                }
                            }
                            A::Hold(k) => x.hold_last = k,
                            A::Torn(i, m, b) => {
                                x.now = now;
                                x.accept();
                                if x.queue.is_empty() {
                                    x.state()
                                } else {
                                    x.torn_state(i % x.queue.len(), m, b)
                                }
                                t.now = now;
                                t.poll()
                            }
                            A::Link(same) => {
                                x.bridge.disconnect();
                                t.poll();
                                let x = t.x.as_mut().unwrap();
                                let name = x.new_session(same);
                                x.bridge.connect(&name);
                                t.now = now;
                                t.poll()
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(i) = placed {
                    let reduces = sh * sg(i.side) < 0 && i.quantity <= d(sh.abs()) && !i.flat_only;
                    said = match t.a.try_place_intent(i) {
                        Ok(e) => {
                            if let Some(VenueEvent::Placed(o)) = e.first() {
                                if reduces {
                                    reductions.insert(o.id);
                                } else {
                                    entries.insert(o.id);
                                }
                            }
                            ev(e)
                        }
                        Err(e) => format!("REFUSED {}", e.sentence()),
                    };
                }
                // What went to the broker by itself.
                let mut sent = vec![];
                let toast = t.a.take_notice().map_or(String::new(), |n| n.words);
                log.push(format!("{a:?} -> {said} | shown {} | {toast}", t.shown()));
                let certain_net = t.x.as_ref().map(|x| x.net);
                if let Some(x) = &mut t.x {
                    let s = x.bridge.take_sent();
                    for q in &s {
                        let kind = q["type"].as_str().unwrap();
                        if !matches!(kind, "submit" | "close" | "cancel") {
                            continue;
                        }
                        sent.push(format!("{kind} {}", q["volume"].as_str().unwrap_or("")));
                        if kind == "cancel" && !own_cancel {
                            let ticket = q["order"].as_u64().unwrap();
                            if asked
                                .iter()
                                .any(|id| t.a.broker().unwrap().order_ref(*id) == Some(ticket))
                            {
                                continue;
                            }
                            *counts.entry("broker withdrawn".into()).or_default() += 1;
                            let of = x.queue.iter().find(|o| o.ticket == ticket).map(|o| o.left);
                            let net = certain_net.unwrap();
                            let id = orders
                                .iter()
                                .chain(t.a.working_orders())
                                .find(|o| t.a.broker().unwrap().order_ref(o.id) == Some(ticket))
                                .map(|o| o.id);
                            let mut hit = |k: String| {
                                let e = bad.entry(k).or_insert((0, String::new()));
                                e.0 += 1;
                                let l = format!(
                                    "{}\n   exchange {}",
                                    log.join("\n   "),
                                    x.log.join(", ")
                                );
                                if e.1.is_empty() || l.len() < e.1.len() {
                                    e.1 = l
                                }
                            };
                            if let Some(left) = of {
                                if left.signum() * net < 0 {
                                    hit(format!("CANCELLED WHILE IT REDUCES {left} net {net}")
                                        .chars()
                                        .take(28)
                                        .collect())
                                }
                            }
                            if let Some(left) = of {
                                if left.signum()
                                    * t.a
                                        .position_summary()
                                        .map_or(0, |o| o.quantity.to_i64().unwrap() * sg(o.side))
                                    < 0
                                {
                                    hit("CANCELLED WHILE THE ACCOUNT SHOWS IT REDUCING".into())
                                }
                            }
                            if t.a.entry_block().is_some() || x.logged_out {
                                hit(format!("CANCELLED IN DOUBT {:?}", t.a.entry_block()))
                            }
                            if !locked && (env("RULES", 0) == 0 || warn) {
                                hit("CANCELLED ON AN OPEN OR WARNED DAY".into())
                            }
                            if id.is_some_and(|id| entries.contains(&id)) {
                                hit("CANCELLED AN ENTRY".into())
                            }
                        }
                    }
                    x.inbox.extend(s);
                }
                if NEW && !broker {
                    let now = t.shown();
                    let mut hit = |k: &str| {
                        let e = bad.entry(k.into()).or_insert((0, String::new()));
                        e.0 += 1;
                        let l = log.join("\n   ");
                        if e.1.is_empty() || l.len() < e.1.len() {
                            e.1 = l
                        }
                    };
                    if matches!(a, A::Print(_)) {
                        for o in &orders {
                            if reductions.contains(&o.id)
                                && !t.a.working_orders().iter().any(|w| w.id == o.id)
                                && was_locked
                                && !warn
                                && now * sg(o.side) > (sh * sg(o.side)).max(0)
                                && entries.is_empty()
                            {
                                hit("SIM OPENED BY A REDUCTION")
                            }
                        }
                        for o in
                            t.a.working_orders()
                                .iter()
                                .filter(|o| reductions.contains(&o.id))
                        {
                            let alone = now * sg(o.side) >= 0;
                            if alone && locked && !warn && t.a.venue().in_flight() == 0 {
                                hit("SIM LEFT AN ORDER WITH NOTHING TO REDUCE")
                            }
                        }
                    }
                    if !own_cancel && !matches!(a, A::Print(_)) {
                        for o in &orders {
                            if !t.a.working_orders().iter().any(|w| w.id == o.id) {
                                hit("SIM CANCELLED BESIDE A PRINT")
                            }
                        }
                    }
                    if matches!(a, A::Print(_)) && toast.contains("the trading lock cancel") {
                        *counts.entry("sim withdrawn or cut".into()).or_default() += 1;
                        if !was_locked && !locked && (env("RULES", 0) == 0 || warn) {
                            hit("SIM CANCELLED ON AN OPEN OR WARNED DAY")
                        }
                    }
                }
                login = matches!(a, A::Link(_) | A::Out(false));
                writeln!(
                    out,
                    "{step}|{a:?}|{}|{}|{sh}|{said}|{}|{sent:?}|{toast}",
                    if warn {
                        "warn"
                    } else if was_locked {
                        "locked"
                    } else {
                        "open"
                    },
                    orders.len(),
                    t.shown()
                )
                .unwrap();
                if !broker && t.a.is_flat() && r.n(3) == 0 {
                    break;
                }
            }
            if let Some(x) = &mut t.x {
                x.answers.clear();
                x.cancel_code = None;
                x.logged_out = false;
                x.hold_last = 0;
            }
            for _ in 0..6 {
                t.pump(900)
            }
            if NEW
                && broker
                && (locked || env("RULES", 0) == 1 && !warn)
                && t.shown() == 0
                && t.a.venue().in_flight() == 0
                && t.a.entry_block().is_none()
            {
                let sent_refused = log.iter().any(|l| l.contains("did not go through"))
                    || log
                        .iter()
                        .any(|l| l.starts_with("NoCancel") || l.starts_with("Link"));
                for o in t.a.working_orders() {
                    if reductions.contains(&o.id) && !sent_refused {
                        let e = bad
                            .entry("LEFT WITH NOTHING TO REDUCE".into())
                            .or_insert((0, log.join("\n   ")));
                        e.0 += 1;
                    }
                }
            }
            if broker && locked && !warn {
                let x = t.x.as_ref().unwrap();
                let flips = x.log.iter().filter(|l| l.starts_with("[expert")).count();
                *counts
                    .entry("broker runs with own fills".into())
                    .or_default() += usize::from(flips > 0);
            }
            if let Some(x) = &t.x {
                let q: i64 = x.queue.iter().map(|o| o.left).sum();
                writeln!(out, "end {} {} orders {}", x.net, t.shown(), q).unwrap();
            }
        }
    }
    if let Ok(p) = std::env::var("TRACE") {
        std::fs::write(p, out).unwrap();
    }
    println!("COUNTS {counts:?}");
    for (k, (c, l)) in &bad {
        println!("FOUND {c}x {k}\n   {l}");
    }
}
