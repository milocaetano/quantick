#![allow(warnings, clippy::all, clippy::pedantic, clippy::restriction)]
//! Throwaway: random orders at the order gate, on the simulator and the fake broker.
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::{Became, LockQuestion, OrderLocks, QuestionKind};
use quantick_paper::fake_broker::{Script, broker};
use quantick_paper::plugin_api::{Answer, Ask, Failure, Question, Reason, Route, Rule};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockMode, LockRules, TradingLock};
use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::*;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::rc::Rc;
quantick_test_support::scratch!();

fn d(v: i64) -> Decimal {
    Decimal::from(v)
}
fn i(v: Decimal) -> i64 {
    v.to_i64().unwrap()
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

#[derive(Debug)]
struct Stand {
    say: Cell<i64>,
    asked: RefCell<Vec<(Ask, QuestionKind, u64)>>,
    told: RefCell<Vec<(u64, bool)>>,
}
fn why() -> Reason {
    Reason {
        rule: Rule {
            id: "stand",
            name: "stand",
        },
        sentence: "STAND".into(),
    }
}
impl OrderLocks for Stand {
    fn asks(&self, route: Route) -> bool {
        route == Route::Sim
    }
    fn judge(&self, q: &Question<'_>, o: &LockQuestion, _: &LockHandle) -> Result<Answer, Failure> {
        self.asked.borrow_mut().push((q.ask, o.kind, o.id));
        match self.say.get() {
            0 => Ok(Answer::Pass),
            1 => Ok(Answer::Refuse(why())),
            2 => Ok(Answer::Trim {
                to: d(1),
                note: why(),
            }),
            3 => Err(Failure::Late),
            _ => Ok(Answer::Warn(why())),
        }
    }
    fn became(&self, o: u64, w: Became<'_>) {
        self.told
            .borrow_mut()
            .push((o, matches!(w, Became::Sent { .. })));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    None,
    Off,
    All,
    Stop,
    Max(i64),
    Beside,
}
#[derive(Debug, Clone)]
enum A {
    Close,
    Part(i64),
    Flatten,
    Halt,
    Place(OrderIntent),
    Strategy(Command),
    Reverse,
    Move(OrderId, i64),
    Leg(OrderId, i64),
    Cancel(OrderId),
    CancelAll,
    Bracket(Option<i64>, Option<i64>),
    OrderBracket(OrderId, Option<i64>, Option<i64>),
    Print(i64),
    Poll,
    Bad(i64),
    Good,
}

struct W {
    a: PaperAccount,
    script: Rc<RefCell<Script>>,
    fake: bool,
    n: u64,
    ms: i64,
    mark: i64,
    truth: i64,
    events: Vec<VenueEvent>,
    said: Vec<String>,
}
impl W {
    fn hear(&mut self) {
        for e in self.a.drain_bot_events() {
            if let VenueEvent::Filled(f) = &e {
                self.truth += sg(f.side) * i(f.quantity);
            }
            self.events.push(e);
        }
        if let Some(n) = self.a.take_notice() {
            self.said.push(n.words);
        }
    }
    fn trade(&mut self, p: i64) -> Trade {
        self.n += 1;
        self.ms += 1000;
        self.mark = p;
        Trade {
            agg_id: self.n,
            timestamp_ms: self.ms,
            price: d(p),
            quantity: d(1),
            side: Side::Buy,
        }
    }
    fn print(&mut self, p: i64) {
        let t = self.trade(p);
        self.a.on_trade(&t);
        self.hear();
        self.poll(3);
    }
    fn poll(&mut self, times: i64) {
        if self.fake {
            for _ in 0..times {
                self.ms += 1;
                self.a.poll_broker(self.ms);
                self.hear();
            }
        }
    }
    fn flying(&self) -> Vec<Order> {
        let mut ids = vec![];
        self.a.venue().in_flight_entries(&mut ids);
        ids.iter()
            .filter_map(|id| self.a.venue().in_flight_entry(*id).cloned())
            .collect()
    }
    /// Every order that may still trade as an entry, resting or on its way.
    fn free(&self) -> Vec<Order> {
        let mut v: Vec<Order> = self
            .a
            .working_orders()
            .iter()
            .filter(|o| !o.is_protective())
            .cloned()
            .collect();
        v.extend(self.flying());
        v
    }
    /// The stop of every contract, nearest first; what is bare.
    fn guards(&self) -> (Vec<(i64, i64)>, i64) {
        let Some(p) = self.a.venue().position() else {
            return (vec![], 0);
        };
        let s = sg(p.side);
        let mut v: Vec<(i64, i64)> = self
            .a
            .working_orders()
            .iter()
            .filter(|o| o.role == OrderRole::StopLoss)
            .map(|o| (i(o.quantity), i(o.price.unwrap())))
            .collect();
        if let Some(x) = p.stop_loss {
            v.push((i(p.quantity), i(x)));
        }
        v.sort_by_key(|(_, x)| -s * x);
        let mut left = i(p.quantity);
        for g in &mut v {
            g.0 = g.0.min(left);
            left -= g.0;
        }
        v.retain(|g| g.0 > 0);
        (v, left)
    }
}

fn world(dir: &ScratchDir, fake: bool, law: Law) -> W {
    let mut a = PaperAccount::with_trades_dir(dir.path().join("p"));
    a.set_symbol("X");
    if law != Law::None {
        a.set_trading_lock(handle(LockRules::default()));
        a.set_lock_asset("X");
    }
    a.set_bot_listening(true);
    let (venue, script) = broker(TradeMode::Demo);
    if fake {
        a.attach_broker(venue);
    }
    let mut w = W {
        a,
        script,
        fake,
        n: 0,
        ms: 0,
        mark: 1000,
        truth: 0,
        events: vec![],
        said: vec![],
    };
    let t = w.trade(1000);
    w.a.seed(&t);
    w.poll(3);
    w
}
fn handle(rules: LockRules) -> LockHandle {
    let l = LockHandle::new(TradingLock::new(rules, None));
    l.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    l
}

fn pick(r: &mut R, w: &W, law: Law, locked: bool) -> A {
    let q = 1 + r.n(4);
    let any = if r.n(2) == 0 { 1 } else { -1 };
    let s = if w.truth != 0 && r.n(5) != 0 {
        -w.truth.signum()
    } else {
        any
    };
    let off = 1 + r.n(8);
    let br = |r: &mut R, at: i64| match r.n(4) {
        0 | 1 => Bracket::none(),
        2 => Bracket::whole(Some(d(at - s * [4, 10, 15][r.n(3) as usize])), None),
        _ => Bracket::whole(
            Some(d(at - s * [4, 10, 15][r.n(3) as usize])),
            Some(d(at + s * 6)),
        ),
    };
    let legs: Vec<OrderId> =
        w.a.working_orders()
            .iter()
            .filter(|o| o.is_protective())
            .map(|o| o.id)
            .collect();
    let free: Vec<Order> = w.free();
    match r.n(if w.fake { 38 } else { 34 }) {
        0 | 1 => A::Close,
        2 | 3 => A::Part(1 + r.n(3)),
        4 => {
            if r.n(3) == 0 {
                A::Flatten
            } else {
                A::Close
            }
        }
        5 => {
            if r.n(4) == 0 {
                A::Halt
            } else {
                A::CancelAll
            }
        }
        6 | 7 => {
            let b = br(r, w.mark);
            A::Place(OrderIntent::market(side(s), d(q)).with_bracket(b))
        }
        8..=11 => {
            let at = w.mark - s * off;
            let b = br(r, at);
            A::Place(OrderIntent::limit(side(s), d(q), d(at)).with_bracket(b))
        }
        12 | 13 => {
            let at = w.mark + s * off;
            let b = br(r, at);
            A::Place(OrderIntent::stop(side(s), d(q), d(at)).with_bracket(b))
        }
        14 => A::Place(OrderIntent::limit(side(s), d(q), d(w.mark - s * off)).only_when_flat()),
        15 => {
            let p = |x: i64, g: i64| ExitPart {
                quantity: Some(d(q)),
                stop_loss: Some(d(w.mark - s * x)),
                take_profit: Some(d(w.mark + s * g)),
            };
            A::Place(
                OrderIntent::market(side(s), d(2 * q))
                    .with_bracket(Bracket::ladder(&[p(3, 3), p(7, 9)]).unwrap()),
            )
        }
        16 => {
            if r.n(2) == 0 {
                A::Reverse
            } else {
                A::Strategy(Command::PlaceMarket {
                    side: side(s),
                    quantity: d(q),
                    bracket: Bracket::none(),
                })
            }
        }
        17 => A::Strategy(Command::PlaceLimit {
            side: side(s),
            quantity: d(q),
            price: d(w.mark - s * off),
            bracket: Bracket::none(),
            cancel_at: None,
            flat_only: r.n(3) == 0,
        }),
        18 | 19 if !free.is_empty() => {
            let o = &free[r.n(free.len() as u64) as usize];
            let x = sg(o.side) * if o.kind == EntryKind::Stop { 1 } else { -1 };
            A::Move(o.id, w.mark + x * off)
        }
        20 if !legs.is_empty() => A::Leg(
            legs[r.n(legs.len() as u64) as usize],
            w.mark + (r.n(2) * 2 - 1) * off,
        ),
        21 if !free.is_empty() => A::Cancel(free[r.n(free.len() as u64) as usize].id),
        22 if !legs.is_empty() => A::Cancel(legs[r.n(legs.len() as u64) as usize]),
        23 | 24 if w.truth != 0 => {
            let t = w.truth.signum();
            A::Bracket(
                (r.n(4) != 0).then(|| w.mark - t * off),
                (r.n(3) == 0).then(|| w.mark + t * off),
            )
        }
        25 if !free.is_empty() => {
            let o = &free[r.n(free.len() as u64) as usize];
            let at = o.price.map_or(w.mark, i);
            let t = sg(o.side);
            A::OrderBracket(
                o.id,
                (r.n(4) != 0).then(|| at - t * off * 2),
                (r.n(3) == 0).then(|| at + t * off),
            )
        }
        34 => A::Bad(r.n(6)),
        35 | 36 => A::Good,
        37 => A::Poll,
        _ => A::Print(if r.n(8) == 0 {
            1000 + r.n(81) - 40
        } else {
            w.mark.clamp(975, 1025) + r.n(17) - 8
        }),
    }
}

struct Bad(BTreeMap<String, (usize, usize, String)>);
impl Bad {
    fn hit(&mut self, k: &str, log: &[String]) {
        let e = self
            .0
            .entry(k.into())
            .or_insert((0, usize::MAX, String::new()));
        e.0 += 1;
        if log.len() < e.1 {
            e.1 = log.len();
            e.2 = log.join("\n    ");
        }
    }
}

fn run(
    fake: bool,
    law: Law,
    warn: bool,
    seeds: std::ops::Range<u64>,
    trace: &mut String,
    counts: &mut BTreeMap<String, usize>,
) -> Bad {
    let mut bad = Bad(BTreeMap::new());
    for seed in seeds {
        let mut r = R((seed + 1).wrapping_mul(0x9E3779B97F4A7C15) | 1);
        for _ in 0..5 {
            r.n(2);
        }
        let dir = ScratchDir::new("leftover");
        let mut w = world(&dir, fake, law);
        let quiet = matches!(law, Law::None | Law::Off);
        let mut log = vec![format!("seed {seed} fake {fake} {law:?} warn {warn}")];
        if quiet {
            writeln!(trace, "# {seed} {fake} {law:?}").unwrap();
        }
        let start = (1 + r.n(4)) * (r.n(2) * 2 - 1);
        let t = start.signum();
        let at = |x: i64| Some(d(1000 - t * x));
        let half = Some(d((start.abs() + 1) / 2));
        let b = match r.n(4) {
            0 => Bracket::none(),
            1 => Bracket::whole(at(9), None),
            2 => Bracket::whole(at(9), at(-9)),
            _ => Bracket::ladder(&[
                ExitPart {
                    quantity: half,
                    stop_loss: at(4),
                    take_profit: at(-5),
                },
                ExitPart {
                    quantity: half,
                    stop_loss: at(9),
                    take_profit: at(-10),
                },
            ])
            .unwrap(),
        };
        w.a.place_intent(OrderIntent::market(side(start), d(start.abs())).with_bracket(b));
        w.hear();
        w.print(1000);
        log.push(format!("start net {start} {:?}", w.guards()));
        assert_eq!(w.truth, start);
        let stand = Rc::new(Stand {
            say: Cell::new(r.n(5)),
            asked: RefCell::default(),
            told: RefCell::default(),
        });
        let lock_at = if quiet {
            i64::MAX
        } else {
            [0, 0, 1, 3][r.n(4) as usize]
        };
        let mut locked = false;
        // Accepted while each alone took off no more than was open.
        let mut exits = BTreeSet::<OrderId>::new();
        // Those already looked at since they lost what they reduced.
        let mut seen = BTreeSet::<OrderId>::new();
        let mut asked_cancel = BTreeSet::<OrderId>::new();
        let mut trouble = 0i64;
        let mut lost_cancels = false;
        let mut opened: Option<usize> = None;
        let steps = 3 + r.n(13);
        for step in 0..steps {
            if step == lock_at && !locked {
                let entries: Vec<OrderId> = w
                    .free()
                    .iter()
                    .filter(|o| !exits.contains(&o.id))
                    .map(|o| o.id)
                    .collect();
                for id in entries {
                    w.a.cancel_order(id);
                }
                w.hear();
                let mut rules = LockRules {
                    mode: if warn {
                        LockMode::Warn
                    } else {
                        LockMode::Refuse
                    },
                    ..LockRules::default()
                };
                match law {
                    Law::Stop => {
                        rules.stop.enabled = true;
                        rules.stop.max_points_per_contract = d(10);
                    }
                    Law::Max(m) => {
                        rules.max_size.enabled = true;
                        rules.max_size.contracts = d(m);
                    }
                    _ => {}
                }
                let l = handle(rules);
                w.a.set_trading_lock(l.clone());
                w.a.set_lock_asset("X");
                if law == Law::All {
                    l.lock_now(w.a.lock_at()).unwrap();
                }
                if law == Law::Beside {
                    w.a.set_order_locks(Some(Rc::clone(&stand) as _));
                }
                locked = true;
                seen.extend(
                    w.free()
                        .iter()
                        .filter(|o| sg(o.side) * w.truth >= 0)
                        .map(|o| o.id),
                );
                log.push("LOCK ON".into());
            }
            if r.n(4) == 0 {
                stand.say.set(r.n(5));
            }
            let act = pick(&mut r, &w, law, locked);
            let before = w.truth;
            let free = w.free();
            let (guards, bare) = w.guards();
            let closing = i(w.a.venue().closing());
            let was_in_trouble = trouble != 0;
            w.events.clear();
            w.said.clear();
            stand.asked.borrow_mut().clear();
            stand.told.borrow_mut().clear();
            let ahead = |dir: i64, except: Option<OrderId>, free: &[Order]| -> i64 {
                free.iter()
                    .filter(|o| {
                        sg(o.side) == dir
                            && Some(o.id) != except
                            && (!exits.contains(&o.id) || o.kind == EntryKind::Market)
                    })
                    .map(|o| i(o.quantity))
                    .sum()
            };
            let alone = |dir: i64, q: i64| dir * before < 0 && q <= before.abs();
            let mut answer = String::new();
            let mut user = false;
            let mut pure = false;
            let mut grows = false;
            let mut must_go = false;
            let mut expect: Option<usize> = None;
            let mut placed: Option<(i64, i64, bool)> = None;
            match act.clone() {
                A::Close => {
                    must_go = before != 0 && closing < before.abs();
                    expect = Some(0);
                    let e = w.a.close_position();
                    answer = format!("{e:?}");
                }
                A::Part(q) => {
                    must_go = before != 0 && closing == 0;
                    expect = Some(0);
                    let e = w.a.dispatch(Command::ClosePartial { quantity: d(q) });
                    w.a.handle_events(e.clone());
                    answer = format!("{e:?}");
                    must_go &= q <= before.abs();
                }
                A::Flatten => {
                    user = true;
                    expect = Some(0);
                    asked_cancel.extend(free.iter().map(|o| o.id));
                    answer = format!("{:?}", w.a.flatten());
                }
                A::Halt => {
                    user = true;
                    expect = Some(0);
                    asked_cancel.extend(free.iter().map(|o| o.id));
                    w.a.halt_all();
                    let e = w.a.venue_mut().resume();
                    w.a.handle_events(e);
                }
                A::CancelAll => {
                    user = true;
                    expect = Some(0);
                    asked_cancel.extend(free.iter().map(|o| o.id));
                    answer = format!("{:?}", w.a.cancel_all_orders());
                }
                A::Cancel(id) => {
                    user = true;
                    expect = Some(0);
                    must_go = true;
                    asked_cancel.insert(id);
                    let e = w.a.cancel_order(id);
                    answer = format!("{e:?}");
                }
                A::Place(o) => {
                    let (dir, q) = (sg(o.side), i(o.quantity));
                    placed = Some((dir, q, o.flat_only));
                    pure = !o.flat_only
                        && alone(dir, q)
                        && q + closing + ahead(dir, None, &free) <= before.abs();
                    grows = o.flat_only || !alone(dir, q);
                    answer = match w.a.try_place_intent(o) {
                        Ok(e) => format!("{e:?}"),
                        Err(e) => format!("REFUSED {}", e.sentence()),
                    };
                }
                A::Strategy(c) => {
                    let (dir, q, f) = match c {
                        Command::PlaceMarket { side, quantity, .. } => {
                            (sg(side), i(quantity), false)
                        }
                        Command::PlaceLimit {
                            side,
                            quantity,
                            flat_only,
                            ..
                        } => (sg(side), i(quantity), flat_only),
                        _ => unreachable!(),
                    };
                    placed = Some((dir, q, f));
                    pure = !fake
                        && !f
                        && alone(dir, q)
                        && q + closing + ahead(dir, None, &free) <= before.abs();
                    grows = !fake && (f || !alone(dir, q));
                    let e = w.a.apply_strategy_command(c);
                    answer = format!("{e:?}");
                    if fake {
                        expect = Some(0);
                    }
                }
                A::Reverse => {
                    w.a.reverse_position(Bracket::none());
                }
                A::Move(id, p) => {
                    let o = free.iter().find(|o| o.id == id).unwrap();
                    pure = !o.flat_only
                        && alone(sg(o.side), i(o.quantity))
                        && i(o.quantity) + closing + ahead(sg(o.side), Some(id), &free)
                            <= before.abs();
                    let e = w.a.amend_order_price(id, d(p));
                    answer = format!("{e:?}");
                    if e.iter()
                        .any(|e| matches!(e, VenueEvent::Updated(x) if x.id == id))
                    {
                        seen.remove(&id);
                        exits.remove(&id);
                        if !o.flat_only && alone(sg(o.side), i(o.quantity)) {
                            exits.insert(id);
                            if closing >= before.abs() && !fake {
                                seen.insert(id);
                            }
                        }
                    }
                }
                A::Leg(id, p) => {
                    let leg =
                        w.a.working_orders()
                            .iter()
                            .find(|o| o.id == id)
                            .unwrap()
                            .clone();
                    let t = before.signum();
                    let away = leg.role == OrderRole::StopLoss && t * p < t * i(leg.price.unwrap());
                    expect = Some(usize::from(away));
                    if !away {
                        must_go = false;
                    }
                    let e = w.a.amend_order_price(id, d(p));
                    answer = format!("{e:?}");
                    user = true;
                    if !away && e.is_empty() {
                        bad.hit(
                            "TIGHTER LEG OR TARGET REFUSED",
                            &[
                                log.clone(),
                                vec![format!("{act:?} -> {answer} {:?}", w.a.peek_toast())],
                            ]
                            .concat(),
                        );
                    }
                }
                A::Bracket(s, t) => {
                    user = true;
                    let dir = before.signum();
                    let away = guards
                        .iter()
                        .any(|(_, g)| s.is_none_or(|s| dir * s < dir * g));
                    expect = Some(usize::from(away));
                    let e = w.a.set_position_bracket(s.map(d), t.map(d));
                    answer = format!("{e:?}");
                    if !away && e.is_err() {
                        bad.hit(
                            "TIGHTER STOP REFUSED",
                            &[log.clone(), vec![format!("{act:?} -> {answer}")]].concat(),
                        );
                    }
                }
                A::OrderBracket(id, s, t) => {
                    let o = free.iter().find(|o| o.id == id).unwrap();
                    pure = !o.flat_only
                        && alone(sg(o.side), i(o.quantity))
                        && i(o.quantity) + closing + ahead(sg(o.side), Some(id), &free)
                            <= before.abs();
                    let e =
                        w.a.set_order_bracket(id, Bracket::whole(s.map(d), t.map(d)));
                    answer = format!("{e:?}");
                }
                A::Print(p) => {
                    if r.n(4) == 0 && fake {
                        let t = w.trade(p);
                        w.a.on_trade(&t);
                        w.hear();
                    } else {
                        w.print(p)
                    }
                }
                A::Poll => w.poll(1),
                A::Bad(k) => {
                    trouble = k + 1;
                    let mut s = w.script.borrow_mut();
                    match k {
                        0 => s.position_unknown = true,
                        1 => s.link = Some(LinkState::Lost),
                        2 => s.silent = true,
                        3 => s.unread = true,
                        4 => {
                            s.loses_cancels = true;
                            lost_cancels = true;
                        }
                        _ => {
                            s.reconcile.mismatches = vec![Mismatch {
                                symbol: "X".into(),
                                ticket: None,
                                kind: MismatchKind::OrderInDoubt {
                                    tag: "q7".into(),
                                    side: Side::Buy,
                                    volume: Decimal::ONE,
                                    price: None,
                                },
                            }]
                        }
                    }
                }
                A::Good => {
                    trouble = 0;
                    let mut s = w.script.borrow_mut();
                    s.position_unknown = false;
                    s.link = None;
                    s.silent = false;
                    s.unread = false;
                    s.loses_cancels = false;
                    s.reconcile.mismatches.clear();
                    drop(s);
                    w.poll(1);
                }
            }
            w.hear();
            let now = w.truth;
            let events = std::mem::take(&mut w.events);
            let placed_id = events.iter().find_map(|e| match e {
                VenueEvent::Placed(o) if !o.is_protective() => Some(o.clone()),
                _ => None,
            });
            let line = format!(
                "{act:?} [{}] net {before} -> {now} | {answer} | {:?}",
                if trouble != 0 { "trouble" } else { "" },
                w.said
            );
            if quiet {
                writeln!(
                    trace,
                    "{step}|{line}|{events:?}|{:?}|{:?}|{:?}",
                    w.a.venue().position(),
                    w.a.working_orders(),
                    w.flying()
                )
                .unwrap();
                continue;
            }
            log.push(line.clone());
            *counts.entry(format!("steps fake {fake}")).or_default() += 1;
            let refused_everything = locked && law == Law::All;
            let mut hit = |k: &str| bad.hit(k, &log);
            // Closing, reducing, cancelling is never refused.
            let no = answer.contains("Rejected") || answer.contains("REFUSED");
            if must_go && !was_in_trouble && no {
                hit("CLOSE OR CANCEL REFUSED");
            }
            if let Some((dir, q, flat_only)) = placed {
                let went = placed_id.is_some();
                if pure && !was_in_trouble && !went {
                    hit("PURE REDUCTION REFUSED");
                }
                if refused_everything && grows && went {
                    hit("GROWING ORDER ACCEPTED");
                }
                if let Some(o) = &placed_id {
                    if !flat_only && alone(dir, i(o.quantity)) {
                        exits.insert(o.id);
                        if closing >= before.abs() && !fake {
                            seen.insert(o.id);
                        }
                    }
                }
            }
            if matches!(act, A::Move(..) | A::OrderBracket(..))
                && pure
                && !was_in_trouble
                && answer == "[]"
                || (matches!(act, A::OrderBracket(..)) && pure && answer.starts_with("Err"))
            {
                hit("MOVE OF A PURE REDUCTION REFUSED");
            }
            // The lock's own cancels.
            for e in &events {
                let VenueEvent::Cancelled { order, .. } = e else {
                    continue;
                };
                if order.is_protective() || asked_cancel.contains(&order.id) || order.flat_only {
                    continue;
                }
                *counts
                    .entry(format!("withdrawn fake {fake} {law:?}"))
                    .or_default() += 1;
                if sg(order.side) * now < 0 {
                    hit("CANCELLED WHILE IT REDUCES");
                }
                if fake && (trouble != 0 && trouble != 3 && trouble != 5) {
                    hit("CANCELLED IN DOUBT");
                }
                if !locked || warn && law != Law::All {
                    hit("CANCELLED WITHOUT A REFUSING LOCK");
                }
                if !exits.contains(&order.id) {
                    hit("CANCELLED AN ENTRY");
                }
                if !w
                    .said
                    .iter()
                    .any(|s| s.contains("the trading lock cancels"))
                {
                    hit("CANCEL NOT SAID");
                }
            }
            if !fake
                && w.a
                    .venue()
                    .position()
                    .map_or(0, |p| sg(p.side) * i(p.quantity))
                    != now
            {
                hit("TRUTH IS WRONG (driver)");
            }
            // Nothing opens or grows.
            let grew =
                now.signum() != 0 && (now.signum() != before.signum() || now.abs() > before.abs());
            if refused_everything && grew {
                if !fake {
                    hit("OPENED OR GREW UNDER A FULL LOCK");
                } else {
                    *counts.entry("broker race opened".into()).or_default() += 1;
                    opened = Some(log.len());
                    let ids: Vec<OrderId> = events
                        .iter()
                        .filter_map(|e| match e {
                            VenueEvent::Filled(f) => match f.role {
                                FillRole::Entry(id) => Some(id),
                                _ => None,
                            },
                            _ => None,
                        })
                        .collect();
                    if ids.iter().any(|id| !exits.contains(id)) {
                        hit("BROKER: AN ENTRY OPENED");
                    }
                    if trouble == 0
                        && !was_in_trouble
                        && matches!(act, A::Print(_))
                        && !w
                            .said
                            .iter()
                            .any(|s| s.contains("against the trading lock"))
                    {
                        hit("BROKER: OPENING NOT SAID (maybe one print without a read)");
                    }
                }
            }
            // No stop lost unasked.
            if locked
                && !user
                && before.signum() == now.signum()
                && !grew
                && (!fake || trouble == 0 && !was_in_trouble) && !events.iter().any(|e| matches!(e, VenueEvent::Filled(f) if matches!(f.role, FillRole::Entry(_)) && sg(f.side) == now.signum()))
            {
                let (g2, bare2) = w.guards();
                if bare2 > bare {
                    hit("A STOP LOST UNASKED");
                }
                if refused_everything && g2.iter().any(|(_, s)| !guards.iter().any(|(_, x)| x == s))
                {
                    hit("A STOP MOVED UNASKED");
                }
            }
            let seen_before = seen.clone();
            // The leftovers.
            let gone = |id: OrderId, w: &W| !w.free().iter().any(|o| o.id == id);
            let asks = stand.asked.borrow().clone();
            let settled = w.a.venue().in_flight() == 0
                || w.flying().len() == w.a.venue().in_flight()
                    && !w.flying().iter().any(|o| !exits.contains(&o.id));
            let looked = matches!(act, A::Print(_))
                && (!fake || trouble == 0 && !was_in_trouble && w.said.len() < 99);
            for o in &free {
                if !exits.contains(&o.id) {
                    continue;
                }
                let filled: i64 = events
                    .iter()
                    .map(|e| match e {
                        VenueEvent::Filled(f) if f.role == FillRole::Entry(o.id) => i(f.quantity),
                        _ => 0,
                    })
                    .sum();
                let left = i(o.quantity) - filled;
                let dir = sg(o.side);
                if dir * now < 0 {
                    seen.remove(&o.id);
                    continue;
                }
                if left == 0 || !looked || !locked || seen.contains(&o.id) || !settled || user {
                    continue;
                }
                let was_flying = w.flying().iter().any(|f| f.side != o.side);
                if was_flying {
                    continue;
                }
                // At a broker the two reads may not be in yet (the print without a read).
                let withdrawn = gone(o.id, &w);
                if fake && step + 1 == steps {
                    continue;
                }
                let held = dir * now;
                let others: i64 = free
                    .iter()
                    .filter(|x| x.id != o.id && sg(x.side) == dir)
                    .map(|x| i(x.quantity))
                    .sum();
                let after = w.free().into_iter().find(|x| x.id == o.id);
                let o = after.as_ref().unwrap_or(o);
                let price = o.price.map_or(w.mark, i);
                let far = o.bracket.parts().next().is_none()
                    || o.bracket
                        .parts()
                        .any(|p| p.stop_loss.is_none_or(|s| (i(s) - price).abs() > 10));
                let (breaks, fits) = match law {
                    Law::Stop => (far, !far),
                    Law::Max(m) => (left + held > m, left + held + others <= m),
                    Law::All => (true, false),
                    _ => (false, false),
                };
                let two_reads = !fake || w.n > 0 && w.said.len() < 99 && w.ms % 1000 >= 0;
                if fake && !withdrawn && breaks {
                    continue;
                } // judged at the end of the run
                seen.insert(o.id);
                *counts
                    .entry(format!("leftovers judged fake {fake} {law:?} warn {warn}"))
                    .or_default() += 1;
                if law == Law::Beside {
                    if asks
                        .iter()
                        .filter(|a| a.1 == QuestionKind::Reprice(o.id))
                        .count()
                        != 1
                    {
                        hit("LEFTOVER NOT ASKED ONCE");
                    }
                    let stays = matches!(stand.say.get(), 0 | 4) || stand.say.get() == 2 && false;
                    if stays == withdrawn {
                        hit("LEFTOVER AGAINST THE LOCK SCRIPT'S ANSWER");
                    }
                    if stand.say.get() == 4 && !w.said.iter().any(|s| s.contains("STAND")) {
                        hit("SCRIPT WARNING NOT SAID");
                    }
                    continue;
                }
                if warn && law != Law::All {
                    if withdrawn {
                        hit("CANCELLED IN WARN MODE");
                    }
                    if !fake
                        && breaks
                        && !w.said.iter().any(|s| s.contains("nothing left to reduce"))
                    {
                        hit("BREAKING LEFTOVER NOT SAID IN WARN MODE");
                    }
                } else {
                    if breaks && !withdrawn {
                        hit("BREAKING LEFTOVER STAYS");
                    }
                    if fits && withdrawn {
                        hit("FITTING LEFTOVER CANCELLED");
                    }
                }
            }
            // What the counting lock is asked.
            if law == Law::Beside && locked && !fake {
                *counts.entry("asks".into()).or_default() += asks.len();
                if let Some(n) = expect {
                    if asks.len() != n {
                        hit(&format!(
                            "ASKED {} NOT {n}: {}",
                            asks.len(),
                            format!("{act:?}").split(['(', ' ']).next().unwrap()
                        ));
                    }
                }
                if placed.is_some() {
                    if pure && !asks.is_empty() {
                        hit("PURE REDUCTION ASKED");
                    }
                    if grows && asks.len() != 1 {
                        hit("GROWING ORDER NOT ASKED ONCE");
                    }
                }
                if pure && matches!(act, A::Move(..) | A::OrderBracket(..)) && !asks.is_empty() {
                    hit("EDIT OF A PURE REDUCTION ASKED");
                }
                if asks.len() > 1 && !matches!(act, A::Print(_)) {
                    hit("ASKED TWICE");
                }
                if matches!(act, A::Print(_)) {
                    for (_, kind, _) in &asks {
                        let QuestionKind::Reprice(id) = kind else {
                            hit("A PRINT ASKED SOMETHING ELSE");
                            continue;
                        };
                        if !exits.contains(id) {
                            hit("A PRINT ASKED ABOUT AN ENTRY");
                        }
                        if seen_before.contains(id) {
                            hit("ASKED AGAIN ABOUT A LEFTOVER THAT STAYED");
                        }
                        let o = free.iter().find(|o| o.id == *id);
                        if o.is_some_and(|o| sg(o.side) * now < 0) {
                            hit("ASKED ABOUT AN EXIT THAT STILL REDUCES");
                        }
                    }
                }
                let told = stand.told.borrow().clone();
                for (_, _, n) in &asks {
                    if told.iter().filter(|t| t.0 == *n).count() > 1 {
                        hit("TOLD TWICE WHAT BECAME OF IT");
                    }
                }
                let goes = matches!(stand.say.get(), 0 | 4);
                if goes {
                    for (_, k, n) in &asks {
                        if !told.contains(&(*n, true)) {
                            hit("NOT TOLD THAT IT WENT");
                        }
                    }
                }
            }
            // Asked twice about one leftover, seen by the ids.
            if law == Law::Beside && matches!(act, A::Print(_)) {
                for (_, k, _) in &asks {
                    if let QuestionKind::Reprice(id) = k {
                        let c = counts.entry(format!("~{seed}:{}", id.0)).or_default();
                        *c += 1;
                    }
                }
            }
        }
        if fake && !quiet {
            let mut s = w.script.borrow_mut();
            s.position_unknown = false;
            s.link = None;
            s.silent = false;
            s.unread = false;
            s.loses_cancels = false;
            s.reconcile.mismatches.clear();
            drop(s);
            w.said.clear();
            let p = w.mark;
            let _ = p;
            w.poll(8);
            log.push(format!(
                "END 8 reads, net {} | {:?} | left {:?}",
                w.truth,
                w.said,
                w.free()
                    .iter()
                    .map(|o| (o.id, o.side, o.quantity, o.price))
                    .collect::<Vec<_>>()
            ));
            if locked && !warn && law == Law::All && w.a.venue().in_flight() == 0 && !lost_cancels {
                if w.free()
                    .iter()
                    .any(|o| exits.contains(&o.id) && sg(o.side) * w.truth >= 0)
                {
                    bad.hit("BROKER: A LEFTOVER STAYS", &log);
                }
            }
            if locked && !warn && law == Law::Stop && w.a.venue().in_flight() == 0 && !lost_cancels
            {
                for o in w.free() {
                    if exits.contains(&o.id) && sg(o.side) * w.truth >= 0 && o.bracket.is_empty() {
                        bad.hit("BROKER: A LEFTOVER WITHOUT A STOP STAYS", &log);
                    }
                }
            }
        }
    }
    let again = counts
        .iter()
        .filter(|(k, v)| k.starts_with('~') && **v > 1)
        .count();
    counts.retain(|k, _| !k.starts_with('~'));
    if again > 0 {
        *counts
            .entry("orders asked about again after they reduced again".into())
            .or_default() += again;
    }
    bad
}

fn report(name: &str, bad: Bad) {
    println!("== {name}: {} kinds", bad.0.len());
    for (k, (n, _, l)) in bad.0 {
        println!("FOUND {n}x {k}\n    {l}");
    }
}
fn runs() -> u64 {
    std::env::var("RUNS")
        .ok()
        .map_or(8000, |s| s.parse().unwrap())
}

#[test]
fn quiet_trace() {
    let mut out = String::new();
    let mut c = BTreeMap::new();
    for fake in [false, true] {
        for law in [Law::None, Law::Off] {
            run(fake, law, false, 0..runs(), &mut out, &mut c);
        }
    }
    if let Ok(p) = std::env::var("QUIET_TRACE") {
        std::fs::write(p, out).unwrap();
    }
}
#[test]
fn gate() {
    let mut out = String::new();
    for fake in [false, true] {
        for (law, warn) in [
            (Law::All, false),
            (Law::All, true),
            (Law::Stop, false),
            (Law::Stop, true),
            (Law::Max(2), false),
            (Law::Max(3), false),
            (Law::Max(3), true),
            (Law::Beside, false),
        ] {
            if fake && law == Law::Beside {
                continue;
            }
            let mut c = BTreeMap::new();
            let bad = run(fake, law, warn, 500_000..500_000 + runs(), &mut out, &mut c);
            println!("COUNTS {c:?}");
            report(&format!("fake {fake} {law:?} warn {warn}"), bad);
        }
    }
}
