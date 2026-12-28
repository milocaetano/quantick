//! The watch over an engine double: each source answers as its words say, and
//! the detached jobs wait until the test runs them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::{Side, Trade};
use quantick_indicators::InputValue;
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits};
use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::inputs::InputChange;
use super::*;
use crate::tab::test_support::{TestTab, tab};

/// Refuses with the newest one-minute close it was shown.
pub(super) const REFUSES: &str = "lock refuses";
/// Runs out of time on every question.
const HANGS: &str = "lock hangs";
/// The engine has no thread for it.
const STARVES: &str = "lock starves";
/// Its answer comes after the time for the question.
const LATE_ANSWER: &str = "lock late";

/// The engine has no core to load it on.
pub(super) const NO_CORE: &str = "no core";

#[derive(Default)]
pub(super) struct Engine {
    jobs: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    pub(super) loads: AtomicU32,
}

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        if source.contains(NO_CORE) {
            let message = "no core".to_owned();
            return Err(ScriptFault::Host { message });
        }
        let known = [REFUSES, HANGS, STARVES, LATE_ANSWER]
            .into_iter()
            .find(|s| source.contains(s));
        Ok(Box::new(Lock(known.ok_or(ScriptFault::OutOfMemory)?)))
    }
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        self.jobs.lock().expect("one thread").push(job);
    }
}

impl Engine {
    pub(super) fn new() -> &'static Self {
        Box::leak(Box::default())
    }
    /// Run the jobs detached so far; how many there were.
    fn run(&self) -> usize {
        let jobs = std::mem::take(&mut *self.jobs.lock().expect("one thread"));
        let count = jobs.len();
        jobs.into_iter().for_each(|job| job());
        count
    }
}

struct Lock(&'static str);

impl Script for Lock {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook != "__quantickAsk" {
            return Ok(json!({
                "declared": {"kind": "lock", "title": self.0, "bars": [["1m", 1]]},
                "inputs": [{"type": "int", "title": "Most", "default": "3"}],
            }));
        }
        if self.0 == HANGS {
            return Err(ScriptFault::OutOfTime { measured: None });
        }
        if self.0 == STARVES {
            let message = "no thread".to_owned();
            return Err(ScriptFault::Host { message });
        }
        if self.0 == LATE_ANSWER {
            return Err(ScriptFault::Late);
        }
        let close = &input["ask"]["bars"]["1m"][0]["close"];
        let most = &input["inputs"]["Most"];
        Ok(json!(["refuse", format!("close {close} most {most}")]))
    }
}

/// The change that sets `Most` to `value`, for `asset` alone when it is named.
pub(super) fn most(value: i64, asset: Option<&str>) -> [InputChange; 1] {
    [InputChange {
        name: "Most".to_owned(),
        asset: asset.map(str::to_owned),
        value: Some(InputValue::Int(value)),
    }]
}

impl LockWatch {
    /// Load `source` and watch it at once.
    fn watch(&mut self, script: &str, source: &str) -> Result<&WatchedLock, JsError> {
        let lock = self.load(script, source)?;
        Ok(self.put(lock))
    }
}

fn watch(engine: &'static Engine) -> LockWatch {
    LockWatch::new(engine, Instant::now)
}

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 40_000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn buy(account: &mut PaperAccount) {
    let one = OrderIntent::market(Side::Buy, Decimal::ONE);
    account.try_place_intent(one).expect("it goes");
}

/// An account marked at 100, its questions recorded as `watch` says.
fn account(watch: &LockWatch) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(PathBuf::new());
    account.set_symbol("LOCKX");
    account.seed(&print(0, 100));
    account.record_lock_questions(watch.watching());
    account
}

/// A chart on prints 1 to `last`, each at a hundred plus its number.
fn chart(last: u64) -> ChartState {
    let mut chart = ChartState::new(TICK.of(50));
    let prints: Vec<Trade> = (1..=last)
        .map(|at| print(at, 100 + i64::try_from(at).expect("small")))
        .collect();
    chart.ingest_backfill(&prints);
    chart
}

/// `count` orders, one at a time, heard by `watch`.
fn orders(watch: &mut LockWatch, count: usize) {
    orders_on(watch, "LOCKX", count);
}

/// [`orders`] of a chart that trades `asset`.
fn orders_on(watch: &mut LockWatch, asset: &str, count: usize) {
    let mut account = account(watch);
    // The asset is kept by the account's seat at the trading lock.
    let lock = TradingLock::new(LockRules::default(), None);
    account.set_trading_lock(LockHandle::new(lock));
    account.set_lock_asset(asset);
    let mut asks = LockAsks::default();
    for _ in 0..count {
        buy(&mut account);
    }
    asks.take(&mut account, &chart(9), false);
    watch.hear(&mut asks);
}

fn told(watch: &LockWatch) -> Vec<String> {
    (watch.after(0))
        .map(|answered| match &answered.answer {
            Ok(answer) => format!("{answer:?}"),
            Err(fault) => format!("{}: {}", fault.code, fault.message),
        })
        .collect()
}

#[test]
fn with_no_lock_nothing_is_recorded_loaded_or_started() {
    let engine = Engine::new();
    let mut watch = watch(engine);
    orders(&mut watch, 3);
    watch.tick(1);
    assert!(watch.waiting.is_empty() && watch.after(0).next().is_none());

    watch.watch("a.js", REFUSES).expect("a lock");
    assert!(watch.watching());
    orders(&mut watch, 1);
    assert!(watch.stop("a.js") && !watch.stop("a.js"));
    let loads = engine.loads.load(Ordering::Relaxed);
    orders(&mut watch, 3);
    watch.tick(2);
    assert_eq!(engine.run(), 0, "no job, and none left from before");
    assert_eq!(engine.loads.load(Ordering::Relaxed), loads);
}

#[test]
fn a_question_sees_the_prints_before_the_order_and_none_after() {
    let mut watch = watch(Engine::new());
    watch.watch("a.js", REFUSES).expect("a lock");
    let mut tab: TestTab = tab();
    let prints: Vec<Trade> = (1..=4).map(|at| print(at, 200)).collect();
    tab.port.events.push_back(FeedEvent::Backfilled(prints));
    let config = crate::tab::test_support::test_config();
    let policy = crate::HistoryPolicy {
        progressive: false,
        venue_lead_in: false,
        frame: crate::HistoryFrame::default(),
    };
    let drain = |tab: &mut TestTab| tab.drain_frame(0, &config, policy);
    drain(&mut tab);
    tab.paper.account_mut().record_lock_questions(true);
    buy(tab.paper.account_mut());
    // The next print is in the same minute, at another price.
    tab.port.events.push_back(FeedEvent::Live(print(5, 999)));
    drain(&mut tab);
    assert_eq!(tab.flow_pane.series.state.trades().len(), 5, "folded in");
    let asked = &tab.core.lock_asks.waiting;
    assert_eq!(asked.len(), 1);
    let answers = judge(watch.runtime, watch.clock, watch.locks(), asked);
    let Ok(LockAnswer::Refuse(why, _)) = &answers[0].answer else {
        panic!("{answers:?}");
    };
    assert_eq!(why, "close \"200\" most 3");
}

#[test]
fn each_order_is_asked_about_with_the_value_of_its_asset() {
    let engine = Engine::new();
    let mut watch = watch(engine);
    watch.watch("a.js", REFUSES).expect("a lock");
    let own = BTreeMap::from([("Most".to_owned(), InputValue::Int(9))]);
    (watch.locks[0].inputs.assets).insert("BTC".to_owned(), own);
    for asset in ["LOCKX", "BTC", "", "LOCKX"] {
        orders_on(&mut watch, asset, 1);
    }
    watch.tick(1);
    engine.run();
    watch.tick(2);
    let told = told(&watch);
    let says = ["most 3", "most 9", "named no asset yet", "most 3"];
    assert_eq!(told.len(), says.len());
    for (told, says) in told.iter().zip(says) {
        assert!(told.contains(says), "{told}");
    }
}

#[test]
fn answers_come_in_order_with_the_inputs_set_and_never_wait_for_the_job() {
    let engine = Engine::new();
    let mut watch = watch(engine);
    watch.watch("a.js", REFUSES).expect("a lock");
    watch.locks[0].inputs.common = vec![InputValue::Int(7)];
    orders(&mut watch, 2);
    watch.tick(10);
    orders(&mut watch, 1);
    watch.tick(20);
    assert_eq!(told(&watch).len(), 0, "the job has not run");
    assert_eq!(engine.run(), 1, "one job at a time");
    watch.tick(30);
    assert_eq!(told(&watch), [r#"Refuse("close \"109\" most 7", None)"#; 2]);
    assert_eq!(engine.run(), 1, "and the order that waited");
    watch.tick(40);
    let kept: Vec<_> = (watch.after(1))
        .map(|answered| (answered.sequence, answered.utc_ms))
        .collect();
    assert_eq!(kept, [(2, 30), (3, 40)]);
    assert!(watch.after(0).all(|answered| answered.spent.is_some()));

    for round in 0..100 {
        orders(&mut watch, 3);
        watch.tick(round);
        engine.run();
    }
    watch.tick(100);
    assert_eq!(watch.after(0).count(), ANSWERS_KEPT);
    assert_eq!(watch.after(302).count(), 1, "the newest are the ones kept");
}

#[test]
fn a_lock_that_keeps_running_out_of_time_is_asked_no_more() {
    let engine = Engine::new();
    let mut watch = watch(engine);
    watch.watch("slow.js", HANGS).expect("it loads");
    watch.watch("good.js", REFUSES).expect("a lock");
    orders(&mut watch, 5);
    watch.tick(1);
    engine.run();
    watch.tick(2);
    assert_eq!(watch.locks()[0].timeouts, MAX_TIMEOUTS);
    let faults = |watch: &LockWatch, code: &str| {
        (told(watch).iter())
            .filter(|told| told.starts_with(code))
            .count()
    };
    let asked = (faults(&watch, OUT_OF_TIME), faults(&watch, NOT_ASKED));
    assert_eq!(asked, (3, 2));
    assert_eq!(faults(&watch, "Refuse"), 5, "the other one goes on");

    orders(&mut watch, 1);
    watch.tick(3);
    engine.run();
    watch.tick(4);
    assert_eq!(faults(&watch, OUT_OF_TIME), 3, "still not asked");
    orders(&mut watch, 1);
    watch.tick(5);
    watch.watch("slow.js", HANGS).expect("it loads");
    engine.run();
    watch.tick(6);
    assert_eq!(watch.locks().len(), 2, "replaced, not doubled");
    assert_eq!(watch.locks()[0].timeouts, 0, "watched again");

    // An engine with no room, or no core in time, says nothing of the script.
    for (at, source, code) in [(7, STARVES, NOT_RUN), (9, LATE_ANSWER, LATE)] {
        watch.watch("slow.js", source).expect("it loads");
        watch.locks[0].timeouts = 2;
        orders(&mut watch, 1);
        watch.tick(at);
        engine.run();
        watch.tick(at + 1);
        assert_eq!(watch.locks()[0].timeouts, 2, "{source}");
        assert_eq!(faults(&watch, code), 1, "{source}");
    }
}

#[test]
fn a_question_not_asked_leaves_an_answer_that_says_why() {
    let engine = Engine::new();
    let mut watch = watch(engine);
    watch.watch("a.js", REFUSES).expect("a lock");
    orders(&mut watch, 1);
    watch.tick(1);
    // Its job has not run, so the next orders wait.
    orders(&mut watch, MAX_WAITING + 2);
    watch.tick(2);
    let told = told(&watch);
    let why = "LOCK_NOT_ASKED: too many orders were waiting to be asked about";
    assert_eq!(told, [why; 2]);
    assert_eq!(watch.waiting.len(), MAX_WAITING);

    // A job the engine dropped answers too, and the next one starts.
    engine.jobs.lock().expect("one thread").clear();
    watch.tick(3);
    let why = "LOCK_NOT_ASKED: its thread ended early";
    assert_eq!(self::told(&watch).last().map(String::as_str), Some(why));
    assert_eq!((watch.waiting.len(), engine.run()), (0, 1));

    // Prints of orders that will not be asked about are let go at once.
    let mut asks = LockAsks::default();
    let mut account = account(&watch);
    for _ in 0..MAX_WAITING + 3 {
        buy(&mut account);
        asks.take(&mut account, &chart(9), false);
    }
    let minute = &watch.locks()[0].declaration.reads[0];
    let held = |asked: &&Asked| asked.prints.bars(minute).is_ok();
    assert_eq!(asks.waiting.iter().filter(held).count(), MAX_WAITING);

    // More than an account keeps between two takes are counted.
    let kept = quantick_paper::account::MAX_LOCK_QUESTIONS;
    orders(&mut watch, kept + 4);
    assert_eq!(watch.lost(), 4);
    let refused = watch.watch("b.js", "not a lock at all").map(|_| ());
    assert!(refused.is_err() && watch.locks().len() == 1);
}
