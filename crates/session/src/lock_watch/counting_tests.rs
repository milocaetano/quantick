//! The counting locks over an engine double, each lock's text the JSON of what it
//! answers: what several come to together, whose list an order is judged by, and
//! what is kept of it. The orders go through a real account.

use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_engine::{Side, Trade};
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits};
use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_paper::report::SessionSource;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::{ClockTime, LockMode, LockRules, RouteAsset, TradingLock};
use quantick_stores::watched_locks::FILE;
use quantick_trading::{Bracket, OrderIntent};
use serde_json::{Value, json};

use super::*;
use crate::lock_watch::LockWatch;
use crate::lock_watch::saved::{LOST_LIST, MAX_WATCHED, WatchRefusal, WatchedLocks};
use crate::paper::TabPaper;
use crate::scratch::ScratchDir;
use quantick_chart::state::ChartState;

/// 2026-12-28 at noon, UTC.
const NOON: i64 = 1_798_459_200_000;
const DAY: i64 = 86_400_000;

struct Engine;
struct Lock(Value);

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let text = source.lines().find(|line| line.starts_with('{'));
        let lock = text.and_then(|text| serde_json::from_str(text).ok());
        Ok(Box::new(Lock(lock.ok_or(ScriptFault::OutOfMemory)?)))
    }
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
}

impl Script for Lock {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook != "__quantickAsk" {
            let bars = self.0.get("bars").cloned().unwrap_or(json!([]));
            return Ok(json!({
                "declared": {"kind": "lock", "title": self.0["title"], "bars": bars},
                "inputs": [{"type": "int", "title": "Most", "default": "3"}],
            }));
        }
        match self.0["says"].as_str() {
            Some("late") => Err(ScriptFault::Late),
            Some("stuck") => Err(ScriptFault::OutOfTime { measured: None }),
            Some("close") => {
                let close = &input["ask"]["bars"]["1m"][0]["close"];
                Ok(json!(["warn", format!("close {close}")]))
            }
            Some("most") => Ok(json!(["warn", format!("most {}", input["inputs"]["Most"])])),
            _ => Ok(self.0["says"].clone()),
        }
    }
}

/// A lock titled `title` that answers `says`.
fn text(title: &str, says: Value) -> String {
    json!({ "title": title, "says": says }).to_string()
}

struct Desk {
    dir: ScratchDir,
    locks: WatchedLocks,
    host: LockHandle,
    now_ms: i64,
}

fn list(dir: &ScratchDir) -> WatchedLocks {
    let mut locks = WatchedLocks::new(LockWatch::new(&Engine, Instant::now));
    locks.open(&dir.join(FILE));
    locks
}

impl Desk {
    fn new() -> Self {
        Self::under(LockRules::default())
    }

    fn under(rules: LockRules) -> Self {
        let dir = ScratchDir::new("counting-locks");
        let mut desk = Self {
            locks: list(&dir),
            dir,
            host: LockHandle::new(TradingLock::new(rules, None)),
            now_ms: NOON,
        };
        desk.tick(0);
        desk
    }

    /// `later` milliseconds on, one tick.
    fn tick(&mut self, later: i64) {
        self.now_ms += later;
        let zone = TzOffset::default();
        let date = CivilDate::from_ms(self.now_ms, zone);
        let time = ClockTime::from_ms(self.now_ms, zone);
        self.host.tell(self.now_ms, date, time);
        self.locks.counting().follow_live(&self.host, self.now_ms);
        self.locks.tick(self.now_ms);
    }

    fn restart(&mut self) {
        self.locks = list(&self.dir);
        self.tick(0);
    }

    /// Have a lock known as `title` answer `says`, and count.
    fn count(&mut self, title: &str, says: Value) {
        self.locks
            .watch(title, &text(title, says), false)
            .expect("a lock");
        self.locks.count(title, true, false).expect("it counts");
    }

    /// A chart whose account is marked at 100, on a live market or a recording.
    fn chart(&self, source: SessionSource) -> TabPaper {
        let mut account = PaperAccount::with_trades_dir(self.dir.join("trades"));
        account.set_symbol("LOCKX");
        account.set_session_source(source);
        account.set_trading_lock(self.host.clone());
        account.set_lock_asset("LOCKX");
        let mut paper = TabPaper::new(account);
        paper.count_with(self.locks.counting());
        paper.account_mut().on_trade(&print(0));
        paper.tell_locks(&prints(0));
        paper
    }

    fn in_force(&self) -> Vec<String> {
        let locks = self.locks.counting().in_force();
        locks.iter().map(|lock| lock.name().to_owned()).collect()
    }
}

/// One print a minute.
fn print(at: i64) -> Trade {
    Trade {
        agg_id: u64::try_from(at).expect("small"),
        timestamp_ms: NOON + at * 60_000,
        price: Decimal::from(100 + at),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn prints(last: i64) -> ChartState {
    let mut chart = ChartState::new(TICK.of(50));
    let prints: Vec<Trade> = (0..=last).map(print).collect();
    chart.ingest_backfill(&prints);
    chart
}

/// Buy `quantity`: what is held after it, and what was said.
fn buy(paper: &mut TabPaper, quantity: i64) -> (i64, String) {
    let account = paper.account_mut();
    let _ = account.take_toast();
    let sent = account.try_place_intent(OrderIntent::market(Side::Buy, quantity.into()));
    let noted = account.take_toast().unwrap_or_default();
    account.on_trade(&print(1));
    let said = match sent {
        Ok(_) => noted,
        Err(EntryRefusal::Lock(why)) => why.sentence,
        Err(other) => panic!("{other:?}"),
    };
    let held = account
        .position_summary()
        .map_or(Decimal::ZERO, |open| open.quantity);
    (held.try_into().expect("whole"), said)
}

#[test]
fn the_strictest_answer_stands_and_names_its_lock() {
    let trim = |to: &str| json!(["trim", to, "size"]);
    let warn = |why: &str| json!(["warn", why]);
    let cases = [
        (vec![json!(["nothing"])], 5, vec![]),
        (vec![json!(["refuse", "why not"])], 0, vec!["A: why not"]),
        (vec![warn("careful")], 5, vec!["A: careful"]),
        (vec![trim("2")], 2, vec!["trimmed to 2 by A: size"]),
        (vec![trim("5")], 5, vec![]),
        (
            vec![warn("one"), json!(["nothing"]), warn("two")],
            5,
            vec!["A: one; C: two"],
        ),
        (
            vec![trim("4"), warn("one"), trim("3")],
            3,
            vec!["trimmed to 3 by C: size"],
        ),
        (
            vec![trim("2"), json!(["refuse", "no"]), warn("x")],
            0,
            vec!["B: no"],
        ),
        (
            vec![json!("late"), json!(["refuse", "no"])],
            0,
            vec!["B: no"],
        ),
        (
            vec![json!(["nothing"]), json!("late")],
            0,
            vec!["B counts", "in time", "Press again"],
        ),
        (
            vec![json!("stuck")],
            0,
            vec!["A counts", "Correct it", "script.stop"],
        ),
        (vec![json!(["what"])], 0, vec!["A counts", "Correct it"]),
        (vec![trim("9")], 0, vec!["A counts", "more than"]),
    ];
    for (locks, held, says) in cases {
        let mut desk = Desk::new();
        for (says, title) in locks.iter().zip(["A", "B", "C"]) {
            desk.count(title, says.clone());
        }
        let mut paper = desk.chart(SessionSource::Live);
        let (open, said) = buy(&mut paper, 5);
        assert_eq!(open, held, "{locks:?}: {said}");
        for part in &says {
            assert!(said.contains(part), "{locks:?}: {said}");
        }
        assert_eq!(said.is_empty(), says.is_empty(), "{locks:?}: {said}");
        let decided = desk.locks.counting().take_decided();
        assert_eq!(decided.len(), 1);
        assert_eq!(decided[0].locks.len(), locks.len(), "every one was asked");
        let outcome = if held == 0 {
            Outcome::Refused
        } else {
            Outcome::Sent(held.into())
        };
        assert_eq!(decided[0].outcome, outcome, "{locks:?}");
    }
}

#[test]
fn a_loosened_stop_stays_when_a_lock_refuses_or_fails() {
    for says in [
        json!(["refuse", "no"]),
        json!("late"),
        json!(["trim", "1", "x"]),
    ] {
        let mut desk = Desk::new();
        let mut paper = desk.chart(SessionSource::Live);
        let stopped = Bracket::whole(Some(90.into()), None);
        let one = OrderIntent::market(Side::Buy, Decimal::ONE).with_bracket(stopped);
        let account = paper.account_mut();
        account.try_place_intent(one).expect("nothing counts");
        account.on_trade(&print(1));
        desk.count("A", says.clone());
        let account = paper.account_mut();
        assert!(
            account.set_position_bracket(Some(80.into()), None).is_err(),
            "{says}"
        );
        account
            .set_position_bracket(Some(95.into()), None)
            .expect("closer");
        account.close_position();
        account.on_trade(&print(2));
        assert!(account.is_flat(), "{says}");
        assert_eq!(desk.locks.counting().take_decided().len(), 1, "{says}");
    }
}

#[test]
fn switching_on_holds_at_once_and_off_waits_once_the_day_has_a_trade() {
    let no = json!(["refuse", "no"]);
    let mut desk = Desk::new();
    let mut paper = desk.chart(SessionSource::Live);
    // In the same frame, with nothing told in between.
    desk.count("A", no.clone());
    assert_eq!(buy(&mut paper, 1).0, 0);
    // Nothing traded: it ends at once.
    desk.locks.count("A", false, false).expect("listed");
    assert!(!desk.locks.counting().waits("A"));
    assert_eq!(buy(&mut paper, 1).0, 1);
    paper.account_mut().close_position();
    paper.account_mut().on_trade(&print(2));

    // The day has a trade: on is still at once, everything else waits.
    desk.count("A", json!(["warn", "old"]));
    assert_eq!(desk.in_force(), ["A"]);
    type Edit = fn(&mut WatchedLocks);
    let edits: [(&str, Edit); 4] = [
        ("off", |locks| {
            locks.count("A", false, true).expect("listed")
        }),
        ("stopped", |locks| {
            assert!(locks.stop("A", false).expect("saves"))
        }),
        ("another text", |locks| {
            let newer = text("A", json!(["nothing"]));
            locks.watch("A", &newer, false).expect("a lock");
        }),
        ("other inputs", |locks| {
            let seven = vec![InputValue::Int(7)];
            locks.set_inputs("A", seven, false).expect("listed");
        }),
    ];
    for (name, edit) in edits {
        edit(&mut desk.locks);
        assert!(desk.locks.counting().waits("A"), "{name}");
        for restarted in [false, true] {
            if restarted {
                desk.restart();
                paper = desk.chart(SessionSource::Live);
            }
            assert!(desk.locks.counting().waits("A"), "{name}");
            let said = buy(&mut paper, 1).1;
            assert!(said.contains("A: old"), "{name}, {restarted}: {said}");
            paper.account_mut().close_position();
            paper.account_mut().on_trade(&print(2));
        }
        // Asked for as it was, nothing waits any more.
        desk.count("A", json!(["warn", "old"]));
        let three = vec![InputValue::Int(3)];
        desk.locks.set_inputs("A", three, false).expect("listed");
        assert!(!desk.locks.counting().waits("A"), "{name}");
    }

    desk.locks.stop("A", false).expect("saves");
    desk.tick(DAY);
    assert!(desk.in_force().is_empty(), "the next session date");
    assert!(!desk.locks.counting().waits("A"));
    assert_eq!(buy(&mut paper, 1).0, 1);
}

#[test]
fn a_change_that_waited_is_kept_once_the_day_takes_it() {
    let mut desk = Desk::new();
    let _flat = desk.chart(SessionSource::Live);
    let mut open = desk.chart(SessionSource::Live);
    desk.count("A", json!(["nothing"]));
    assert_eq!(buy(&mut open, 1).0, 1);
    desk.locks.stop("A", false).expect("saves");
    assert_eq!(desk.in_force(), ["A"], "a position is open");
    drop(open);
    desk.tick(1);
    assert!(desk.in_force().is_empty());
    desk.locks = list(&desk.dir);
    assert!(desk.in_force().is_empty(), "as the file has it");
}

#[test]
fn a_traded_day_counts_no_more_locks_than_may_be_watched() {
    let mut desk = Desk::new();
    let mut paper = desk.chart(SessionSource::Live);
    for at in 0..MAX_WATCHED {
        desk.count(&format!("L{at}"), json!(["nothing"]));
    }
    assert_eq!(buy(&mut paper, 1).0, 1);
    desk.locks.stop("L0", false).expect("saves");
    let one_more = text("M", json!(["nothing"]));
    desk.locks.watch("M", &one_more, false).expect("a lock");
    let refused = desk.locks.count("M", true, false);
    assert!(matches!(refused, Err(WatchRefusal::TooManyToday)));
    assert_eq!(desk.in_force().len(), MAX_WATCHED);
}

/// A recording's day refuses no change, so a lock taken off makes room early.
#[test]
fn a_recording_counts_no_more_locks_than_may_be_watched() {
    let mut desk = Desk::new();
    for at in 0..MAX_WATCHED {
        desk.count(&format!("L{at}"), json!(["nothing"]));
    }
    let mut played = desk.chart(SessionSource::Replay);
    let mut asked = |desk: &Desk| {
        assert_eq!(buy(&mut played, 1).1, "");
        let decided = desk.locks.counting().take_decided();
        let locks = &decided.last().expect("asked").locks;
        let names: Vec<_> = locks.iter().map(|one| one.lock.name().to_owned()).collect();
        names
    };
    let all = asked(&desk);
    assert_eq!(all.len(), MAX_WATCHED);
    // Its day has a trade: the one taken off stays, until another needs the room.
    desk.locks.stop("L0", false).expect("saves");
    assert_eq!(asked(&desk), all);
    desk.count("new", json!(["nothing"]));
    let now = asked(&desk);
    assert_eq!(now.len(), MAX_WATCHED);
    assert_eq!((now[0].as_str(), now[15].as_str()), ("L1", "new"));
}

#[test]
fn a_lock_on_a_locked_day_goes_on_until_the_next() {
    let mut desk = Desk::new();
    let _paper = desk.chart(SessionSource::Live);
    desk.count("A", json!("most"));
    desk.host
        .lock_now(RouteAsset {
            route: Route::Sim,
            asset: "LOCKX",
        })
        .expect("a date is told");
    desk.locks.stop("A", false).expect("saves");
    assert_eq!(desk.in_force(), ["A"]);
    desk.restart();
    assert_eq!(desk.in_force(), ["A"]);
    desk.tick(DAY);
    assert!(desk.in_force().is_empty());
}

#[test]
fn a_brokers_order_is_never_held_back() {
    for mode in [TradeMode::Demo, TradeMode::Real] {
        let mut desk = Desk::new();
        desk.count("A", json!(["refuse", "no"]));
        let mut paper = desk.chart(SessionSource::Live);
        let account = paper.account_mut();
        let (venue, script) = broker(mode);
        account.attach_broker(venue);
        let one = OrderIntent::market(Side::Buy, Decimal::ONE);
        account.try_place_intent(one).expect("it goes");
        assert_eq!(script.borrow().submits, 1, "{mode:?}");
        assert!(desk.locks.counting().take_decided().is_empty());
    }
}

#[test]
fn each_recording_has_a_day_of_its_own_beside_the_live_one() {
    let mut desk = Desk::new();
    let mut live = desk.chart(SessionSource::Live);
    desk.count("A", json!(["warn", "old"]));
    // Traded: the live day keeps A, and so does the first recording's.
    let mut first = desk.chart(SessionSource::Replay);
    for paper in [&mut live, &mut first] {
        assert!(buy(paper, 1).1.contains("A: old"));
        paper.account_mut().close_position();
        paper.account_mut().on_trade(&print(2));
    }
    desk.locks.stop("A", false).expect("saves");
    let mut second = desk.chart(SessionSource::Replay);
    assert!(buy(&mut live, 1).1.contains("A: old"));
    assert!(
        buy(&mut first, 1).1.contains("A: old"),
        "its day has a trade"
    );
    assert_eq!(buy(&mut second, 1), (1, String::new()), "a new day");

    // Another lock counts at once in all three.
    desk.count("B", json!(["warn", "new"]));
    for paper in [&mut live, &mut first, &mut second] {
        assert!(buy(paper, 1).1.contains("B: new"));
    }
    // On and off again between two orders: a day with a trade keeps it.
    desk.count("C", json!(["warn", "brief"]));
    first.tell_locks(&prints(2));
    desk.locks.stop("C", false).expect("saves");
    assert!(buy(&mut first, 1).1.contains("C: brief"));
    // Jumps ahead, each on a day of its own until it lands, lose nothing.
    for ahead in [3, 4, 5] {
        first.account_mut().reset_timeline();
        first.tell_locks(&prints(ahead));
        first.account_mut().seed(&print(ahead));
        first.tell_locks(&prints(ahead));
    }
    assert!(buy(&mut first, 1).1.contains("A: old"));
    // A jump back starts the first one's day again, without A.
    let account = first.account_mut();
    account.reset_timeline();
    account.seed(&print(0));
    let said = buy(&mut first, 1).1;
    assert!(
        said.contains("B: new") && !said.contains("A: old"),
        "{said}"
    );
    assert!(buy(&mut live, 1).1.contains("A: old"));
}

#[test]
fn a_recording_does_not_escape_what_an_agent_loosened_live() {
    for (by_agent, asked) in [(true, 1), (false, 0)] {
        let mut desk = Desk::new();
        let mut live = desk.chart(SessionSource::Live);
        assert_eq!(buy(&mut live, 1).0, 1);
        desk.count("A", json!(["nothing"]));
        desk.locks.stop("A", by_agent).expect("saves");
        let mut played = desk.chart(SessionSource::Replay);
        assert_eq!(buy(&mut played, 1).0, 1);
        let decided = desk.locks.counting().take_decided();
        assert_eq!(decided.len(), asked, "by an agent: {by_agent}");
    }
}

#[test]
fn a_lock_reads_the_charts_bars_as_it_was_last_told() {
    let mut desk = Desk::new();
    let source = json!({ "title": "A", "says": "close", "bars": [["1m", 1]] }).to_string();
    let mut paper = desk.chart(SessionSource::Live);
    desk.locks.watch("A", &source, false).expect("a lock");
    desk.locks.count("A", true, false).expect("listed");
    // Told once a tick and by each print, the first after a change of the list.
    for (last, tick) in [(3, false), (4, false), (7, true), (9, false)] {
        if tick {
            paper.tell_locks(&prints(last));
        } else {
            paper.tell_locks_print(&prints(last));
        }
        let said = buy(&mut paper, 1).1;
        assert!(
            said.contains(&format!("close \"{}\"", 100 + last)),
            "{said}"
        );
    }
    // Off for a while, then on in the frame of the order: no old bar is read.
    paper.account_mut().close_position();
    paper.account_mut().on_trade(&print(2));
    desk.tick(DAY);
    desk.locks.count("A", false, false).expect("listed");
    paper.tell_locks(&prints(9));
    desk.locks.count("A", true, false).expect("listed");
    let _ = buy(&mut paper, 1);
    let decided = desk.locks.counting().take_decided();
    assert!(decided.last().expect("asked").ask.bars["1m"].is_err());
    paper.tell_locks(&prints(9));
    // Another market's order never reads these.
    paper.account_mut().set_symbol("OTHER");
    paper.account_mut().on_trade(&print(0));
    let _ = buy(&mut paper, 1);
    let decided = desk.locks.counting().take_decided();
    let bars = &decided.last().expect("asked").ask.bars["1m"];
    assert!(bars.is_err(), "{bars:?}");
}

#[test]
fn what_was_decided_is_kept_and_answered() {
    let mut rules = LockRules {
        mode: LockMode::Refuse,
        ..LockRules::default()
    };
    rules.max_size.enabled = true;
    rules.max_size.contracts = 3.into();
    let mut desk = Desk::under(rules);
    desk.count("A", json!(["trim", "2", "size"]));
    desk.count("B", json!(["nothing"]));
    let mut paper = desk.chart(SessionSource::Live);
    assert_eq!(buy(&mut paper, 5).0, 2);
    desk.tick(1);
    let file = desk.dir.join(quantick_stores::lock_decisions::FILE);
    let rows = std::fs::read_to_string(&file).expect("kept");
    let rows: Vec<Value> = (rows.lines())
        .map(|row| serde_json::from_str(row).expect("JSON"))
        .collect();
    assert_eq!(rows.len(), 3, "two texts and the decision");
    let decision = &rows[2]["decision"];
    assert_eq!(
        decision["question"]["quantity"], "3",
        "what the trading lock let go"
    );
    assert_eq!(decision["locks"][0]["answer"]["says"], "trim");
    assert_eq!(decision["locks"][1]["inputs"]["Most"], 3);
    let order = json!({ "became": "sent", "quantity": "2" });
    assert_eq!(decision["outcome"]["order"], order);
    let answers: Vec<_> = desk.locks.watch.after(0).collect();
    assert_eq!(answers.len(), 2, "not asked again after it went");
    assert_eq!(answers[0].outcome, Some(Outcome::Sent(2.into())));

    // A record that cannot be written changes no order, and is said.
    std::fs::remove_file(&file).expect("goes");
    std::fs::create_dir(&file).expect("a folder in its place");
    paper.account_mut().close_position();
    paper.account_mut().on_trade(&print(2));
    assert_eq!(buy(&mut paper, 5).0, 2);
    desk.tick(1);
    assert!(desk.locks.not_kept().is_some());
}

#[test]
fn a_lock_that_does_not_load_and_a_lost_list_refuse_until_they_are_stopped() {
    let mut desk = Desk::new();
    desk.count("A", json!(["nothing"]));
    let path = desk.dir.join(FILE);
    let kept = std::fs::read_to_string(&path).expect("kept");
    let broken = kept.replace("title", "tidle").replace("\"says\"", "says");
    for (text, name) in [(Some(broken), "A"), (None, LOST_LIST)] {
        match text {
            Some(text) => std::fs::write(&path, text).expect("writes"),
            None => std::fs::remove_file(&path).expect("goes"),
        }
        for start in ["first", "second"] {
            desk.restart();
            let mut paper = desk.chart(SessionSource::Live);
            let (held, said) = buy(&mut paper, 1);
            assert_eq!(held, 0, "{name}, {start}");
            assert!(
                said.contains(name) && said.contains("script.stop"),
                "{said}"
            );
        }
    }
    desk.locks.stop(LOST_LIST, false).expect("listed");
    let mut paper = desk.chart(SessionSource::Live);
    assert_eq!(buy(&mut paper, 1).0, 1);
}

/// Throwaway probe of pull request 2771.
mod probe {
    use std::collections::BTreeSet;

    use quantick_paper::route::Actor;

    use super::*;

    /// When a chart is told what it holds.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Told {
        /// The whole lookup at every print, as before the change.
        EachPrint,
        /// The product's way.
        OncePerTick,
        /// Only at a tick: shows that the probe sees a stale chart.
        Never,
    }

    struct Seat {
        paper: TabPaper,
        base: i64,
        last: i64,
    }

    fn at(base: i64, last: i64) -> Trade {
        Trade {
            price: Decimal::from(base + last),
            ..print(last)
        }
    }

    impl Seat {
        fn state(&self) -> ChartState {
            let mut chart = ChartState::new(TICK.of(50));
            let prints: Vec<Trade> = (0..=self.last).map(|n| at(self.base, n)).collect();
            chart.ingest_backfill(&prints);
            chart
        }
    }

    #[derive(Default, Debug)]
    struct Seen {
        on_prints: usize,
        with_bars: usize,
        recorded: usize,
        full: usize,
        left_over: usize,
        most: usize,
        steps: BTreeSet<Decimal>,
    }

    struct World {
        desk: Desk,
        told: Told,
        seats: Vec<Seat>,
        random: u64,
        trace: Vec<String>,
        seen: Seen,
    }

    fn patient() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn patient_desk() -> Desk {
        let mut desk = Desk::new();
        desk.locks = WatchedLocks::new(LockWatch::new(&Engine, patient));
        desk.locks.open(&desk.dir.join(FILE));
        desk.tick(0);
        desk
    }

    fn wanted(desk: &Desk) -> Vec<String> {
        let locks = desk.locks.watch.locks().iter();
        let counting = locks.filter(|lock| lock.counts);
        counting.map(|lock| lock.script.clone()).collect()
    }

    impl World {
        fn new(told: Told, seed: u64) -> Self {
            let mut desk = patient_desk();
            for at in 0..MAX_WATCHED {
                desk.count(&format!("L{at}"), json!(["nothing"]));
            }
            let sources = [
                SessionSource::Live,
                SessionSource::Replay,
                SessionSource::Live,
                SessionSource::Replay,
            ];
            let seats = sources.into_iter().zip(1_i64..).map(|(source, n)| Seat {
                paper: desk.chart(source),
                base: n * 1_000,
                last: 3,
            });
            let seats = seats.collect();
            let mut world = Self {
                desk,
                told,
                seats,
                random: seed,
                trace: Vec::new(),
                seen: Seen::default(),
            };
            for seat in 0..world.seats.len() {
                world.print(seat);
            }
            world.tick();
            world
        }

        fn pick(&mut self, of: u64) -> u64 {
            self.random = self
                .random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.random >> 33) % of
        }

        fn tick(&mut self) {
            self.desk.tick(1);
            for seat in &self.seats {
                seat.paper.tell_locks(&seat.state());
            }
        }

        fn print(&mut self, seat: usize) {
            let told = self.told;
            let seat = &mut self.seats[seat];
            seat.last += 1;
            let now = at(seat.base, seat.last);
            seat.paper.account_mut().on_trade(&now);
            match told {
                Told::EachPrint => seat.paper.tell_locks(&seat.state()),
                Told::OncePerTick => seat.paper.tell_locks_print(&seat.state()),
                Told::Never => {}
            }
        }

        /// One order; `fresh` when the chart's newest print came just before it.
        fn order(&mut self, seat: usize, side: Side, fresh: bool) {
            let step_no = self.trace.len();
            let wanted = wanted(&self.desk);
            let _ = self.desk.locks.counting().take_decided();
            let Seat { paper, base, last } = &mut self.seats[seat];
            let price = Decimal::from(*base + *last);
            let account = paper.account_mut();
            let step = account.symbol_money().map(|money| money.size_step);
            let _ = account.take_toast();
            let was_flat = account.is_flat();
            let said = match account.try_place_intent(OrderIntent::market(side, Decimal::ONE)) {
                Ok(events) => format!("sent, {} events", events.len()),
                Err(refusal) => refusal.sentence(),
            };
            let toast = account.take_toast();
            let decided = self.desk.locks.counting().take_decided();
            for one in &decided {
                let names: Vec<&str> = (one.locks.iter())
                    .map(|counted| counted.lock.saved.script.as_str())
                    .collect();
                let unique: BTreeSet<&str> = names.iter().copied().collect();
                let place = format!("{:?}, order {step_no}, chart {seat}", self.told);
                assert_eq!(unique.len(), names.len(), "{place}: twice in {names:?}");
                assert!(names.len() <= MAX_WATCHED, "{place}: {names:?}");
                for lock in &wanted {
                    let asked = unique.contains(lock.as_str());
                    assert!(asked, "{place}: {lock} is wanted, asked {names:?}");
                }
                self.seen.most = self.seen.most.max(names.len());
                if one.replay {
                    self.seen.recorded += 1;
                    self.seen.full += usize::from(names.len() == MAX_WATCHED);
                    self.seen.left_over += usize::from(names.len() > wanted.len());
                }
                if fresh && self.told != Told::Never {
                    self.seen.on_prints += 1;
                    assert_eq!(one.ask.last, Ok(price), "{place}: the last price");
                    assert_eq!(one.ask.step.clone().ok(), step, "{place}: the step");
                    self.seen.steps.extend(step);
                    if let Some(bars) = one.ask.bars.get("1m") {
                        self.seen.with_bars += 1;
                        let bars = bars.as_ref();
                        let close = bars.map(|bars| bars.last().map(|bar| bar.bar.close));
                        assert_eq!(close, Ok(Some(price)), "{place}: the newest bar");
                    }
                }
            }
            // An order that only reduces is asked of nobody.
            if decided.is_empty() && fresh && was_flat {
                assert!(wanted.is_empty(), "{seat}: nobody asked, wanted {wanted:?}");
            }
            let mut told = format!("chart {seat} {side:?}: {said}, {toast:?}");
            for one in &decided {
                told += &format!(
                    "\n  {:?} replay {} {:?}\n  = {:?} {:?}",
                    one.order, one.replay, one.ask, one.answer, one.outcome
                );
                for counted in &one.locks {
                    let saved = &counted.lock.saved;
                    told += &format!("\n  {saved:?} {:?}", counted.answer);
                }
            }
            self.trace.push(told);
        }

        fn change(&mut self, what: u64) {
            let by_agent = self.pick(4) == 0;
            let script = format!("L{}", self.pick(24));
            let seat = usize::try_from(self.pick(4)).expect("small");
            match what {
                0..=2 | 5 => {
                    let version = self.pick(1_000);
                    let source = match self.pick(4) {
                        0 => json!({"title": script, "says": "close", "bars": [["1m", 1]]}),
                        1 => json!({
                            "title": script,
                            "says": ["warn", format!("v{version}")],
                            "bars": [["5m", 2]],
                        }),
                        2 => json!({"title": script, "says": "most"}),
                        _ => json!({"title": script, "says": ["warn", format!("v{version}")]}),
                    };
                    let watched = self
                        .desk
                        .locks
                        .watch(&script, &source.to_string(), by_agent);
                    if watched.is_ok() {
                        let _ = self.desk.locks.count(&script, true, by_agent);
                    }
                }
                3 => _ = self.desk.locks.count(&script, false, by_agent),
                4 => _ = self.desk.locks.stop(&script, by_agent),
                6 => {
                    let most = vec![InputValue::Int(self.pick(9).cast_signed())];
                    _ = self.desk.locks.set_inputs(&script, most, by_agent);
                }
                7 | 8 => {
                    let step = ["1", "0.5", "0.1", "0.01"][self.pick(4) as usize];
                    let account = self.seats[seat].paper.account_mut();
                    let edit = account
                        .money_edit(None, Some("1"), Some(step), Some("BRL"))
                        .expect("a step");
                    account
                        .apply_money_edit(edit, Actor::Trader)
                        .expect("the trader's");
                }
                9 => {
                    let symbol = ["LOCKX", "OTHER"][self.pick(2) as usize];
                    let _ = self.seats[seat].paper.account_mut().set_symbol(symbol);
                }
                10 => {
                    let account = self.seats[seat].paper.account_mut();
                    let next = match account.session_source() {
                        SessionSource::Live => SessionSource::Replay,
                        _ => SessionSource::Live,
                    };
                    let _ = account.reset_timeline();
                    account.set_session_source(next);
                }
                11 | 12 => {
                    let ahead = self.pick(2) == 0;
                    let seat = &mut self.seats[seat];
                    let account = seat.paper.account_mut();
                    if account.session_source() == SessionSource::Replay {
                        let _ = account.reset_timeline();
                        seat.last = if ahead { seat.last + 3 } else { 3 };
                        account.seed(&at(seat.base, seat.last));
                    }
                }
                _ => self.desk.tick(DAY),
            }
        }

        fn run(mut self, steps: usize) -> (Vec<String>, Seen) {
            for _ in 0..steps {
                let seat = usize::try_from(self.pick(4)).expect("small");
                let side = [Side::Buy, Side::Sell][self.pick(2) as usize];
                match self.pick(12) {
                    0..=3 => {
                        self.print(seat);
                        if self.pick(2) == 0 {
                            self.order(seat, side, true);
                        }
                    }
                    4 => self.order(seat, side, false),
                    5 => self.tick(),
                    _ => {
                        let what = self.pick(14);
                        self.change(what);
                        match self.pick(3) {
                            // The very next print, on every chart.
                            0 => {
                                for seat in 0..self.seats.len() {
                                    self.print(seat);
                                    self.order(seat, side, true);
                                }
                            }
                            // By hand, before any print.
                            1 => self.order(seat, side, false),
                            _ => {}
                        }
                    }
                }
            }
            (self.trace, self.seen)
        }
    }

    #[test]
    fn told_once_a_tick_every_order_is_judged_as_when_told_at_each_print() {
        let (mut stale, mut full) = (0, 0);
        for seed in 1..=8 {
            let (before, _) = World::new(Told::EachPrint, seed).run(500);
            let (now, seen) = World::new(Told::OncePerTick, seed).run(500);
            for (at, (before, now)) in before.iter().zip(&now).enumerate() {
                assert!(
                    before == now,
                    "seed {seed}, order {at}\n{before}\n---\n{now}"
                );
            }
            assert_eq!(before.len(), now.len());
            assert!(
                seen.on_prints > 50
                    && seen.with_bars > 20
                    && seen.recorded > 50
                    && seen.left_over > 5
                    && seen.most == MAX_WATCHED
                    && seen.steps.len() > 2,
                "seed {seed} tried too little: {seen:?}"
            );
            full += seen.full;
            let (never, _) = World::new(Told::Never, seed).run(500);
            stale += usize::from(never != now);
        }
        assert!(full > 40, "a full recording was seldom asked: {full}");
        assert_eq!(stale, 8, "a chart that is not told at a print is seen");
    }

    /// The scripts asked about one order of `paper`, and that it went.
    fn asked(desk: &Desk, paper: &mut TabPaper) -> Vec<String> {
        assert_eq!(buy(paper, 1).1, "");
        let decided = desk.locks.counting().take_decided();
        assert_eq!(decided.len(), 1);
        let locks = decided[0].locks.iter();
        locks.map(|one| one.lock.saved.script.clone()).collect()
    }

    fn named(names: impl IntoIterator<Item = usize>, more: &[&str]) -> Vec<String> {
        let names = names.into_iter().map(|at| format!("L{at}"));
        names
            .chain(more.iter().map(|&one| one.to_owned()))
            .collect()
    }

    #[test]
    fn the_oldest_taken_off_go_first_and_only_as_many_as_needed() {
        let mut desk = patient_desk();
        for at in 0..MAX_WATCHED {
            desk.count(&format!("L{at}"), json!(["nothing"]));
        }
        let mut played = desk.chart(SessionSource::Replay);
        let mut fresh = desk.chart(SessionSource::Replay);
        assert_eq!(asked(&desk, &mut played), named(0..16, &[]));
        for at in [5, 0, 2] {
            desk.locks.stop(&format!("L{at}"), false).expect("saves");
        }
        assert_eq!(asked(&desk, &mut played), named(0..16, &[]), "all stay");
        let mut seen = Vec::new();
        for new in ["N1", "N2", "N3"] {
            desk.count(new, json!(["nothing"]));
            seen.push(asked(&desk, &mut played));
        }
        assert_eq!(seen[0], named(1..16, &["N1"]));
        assert_eq!(seen[1], named((1..16).filter(|at| *at != 2), &["N1", "N2"]));
        let all = named(
            (1..16).filter(|at| ![2, 5].contains(at)),
            &["N1", "N2", "N3"],
        );
        assert_eq!(seen[2], all);
        // One nothing was traded on yet goes by the wanted list alone.
        let mut wanted_now = wanted(&desk);
        wanted_now.sort();
        let mut there = asked(&desk, &mut fresh);
        there.sort();
        assert_eq!(there, wanted_now);
        // One that went, added again, takes the place of another taken off.
        desk.locks.stop("L1", false).expect("saves");
        desk.count("L0", json!(["nothing"]));
        let back = asked(&desk, &mut played);
        assert_eq!(back.len(), 16);
        assert!(!back.contains(&"L1".to_owned()) && back.contains(&"L0".to_owned()));
    }

    #[test]
    fn the_live_day_refuses_a_seventeenth_beside_a_recording_and_after_an_agent() {
        for by_agent in [false, true] {
            let mut desk = patient_desk();
            let mut live = desk.chart(SessionSource::Live);
            for at in 0..MAX_WATCHED {
                desk.count(&format!("L{at}"), json!(["nothing"]));
            }
            let mut played = desk.chart(SessionSource::Replay);
            assert_eq!(asked(&desk, &mut live).len(), 16);
            assert_eq!(asked(&desk, &mut played).len(), 16);
            desk.locks.stop("L3", by_agent).expect("saves");
            desk.locks
                .watch("M", &text("M", json!(["nothing"])), by_agent)
                .expect("watched");
            let refused = desk.locks.count("M", true, by_agent).expect_err("17th");
            let said = refused.to_string();
            assert!(
                said.starts_with("16 locks count today already; one more can from "),
                "{said}"
            );
            for paper in [&mut live, &mut played] {
                assert_eq!(asked(&desk, paper), named(0..16, &[]), "{by_agent}");
            }
            // The next session date it can, on both.
            desk.tick(DAY);
            desk.locks.count("M", true, by_agent).expect("a new day");
            let now = asked(&desk, &mut live);
            assert!(now.len() == 16 && now.contains(&"M".to_owned()), "{now:?}");
            assert!(!now.contains(&"L3".to_owned()), "{now:?}");
            assert_eq!(asked(&desk, &mut played), now, "{by_agent}");
        }
    }

    #[test]
    fn a_chart_no_lock_counts_on_settles_and_holds_nothing() {
        let mut desk = patient_desk();
        let chart = desk.locks.counting().chart();
        let mut paper = desk.chart(SessionSource::Live);
        assert!(chart.idle() && !chart.out_of_date() && !chart.told());
        let source = text("A", json!(["refuse", "no"]));
        desk.locks.watch("A", &source, false).expect("watched");
        assert!(chart.idle() && !chart.out_of_date() && !chart.told());
        paper.tell_locks_print(&prints(4));
        assert_eq!(buy(&mut paper, 1), (1, String::new()));
        assert!(desk.locks.counting().take_decided().is_empty());
    }
}
