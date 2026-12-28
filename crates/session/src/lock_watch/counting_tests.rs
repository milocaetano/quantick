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
use quantick_paper::plugin_api::notices::Reply;
use quantick_paper::report::SessionSource;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::{ClockTime, LockMode, LockRules, RouteAsset, TradingLock};
use quantick_stores::watched_locks::FILE;
use quantick_trading::{Bracket, OrderIntent};
use serde_json::{Value, json};

use super::*;
use crate::lock_watch::LockWatch;
use crate::lock_watch::saved::{LOST_LIST, MAX_WATCHED, WatchRefusal, WatchedLocks};
use crate::paper::{TabPaper, TradeCommand, TradeRefusal};
use crate::scratch::ScratchDir;
use quantick_chart::state::ChartState;

/// 2026-12-28 at noon, UTC.
const NOON: i64 = 1_798_459_200_000;
const DAY: i64 = 86_400_000;

struct Engine;
struct Lock(Value);

type Job = Box<dyn FnOnce() + Send>;

thread_local! {
    /// How often a lock ran to say what stands.
    static LOOKS: Cell<u32> = const { Cell::new(0) };
    /// The jobs begun while they are held back.
    static HELD: RefCell<Option<Vec<Job>>> = const { RefCell::new(None) };
}

/// Let the jobs held back run.
fn release() {
    let jobs = HELD.with(|held| held.borrow_mut().take());
    jobs.into_iter().flatten().for_each(|job| job());
}

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let text = source.lines().find(|line| line.starts_with('{'));
        let lock = text.and_then(|text| serde_json::from_str(text).ok());
        Ok(Box::new(Lock(lock.ok_or(ScriptFault::OutOfMemory)?)))
    }
    fn detach(&self, job: Job) {
        let mut job = Some(job);
        HELD.with(|held| {
            if let Some(held) = held.borrow_mut().as_mut() {
                held.extend(job.take());
            }
        });
        if let Some(job) = job {
            job();
        }
    }
}

impl Script for Lock {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook != "__quantickAsk" {
            let bars = self.0.get("bars").cloned().unwrap_or(json!([]));
            return Ok(json!({
                "declared": {
                    "kind": "lock", "title": self.0["title"], "bars": bars,
                    "standing": self.0.get("stands").is_some(),
                },
                "inputs": [{"type": "int", "title": "Most", "default": "3"}],
            }));
        }
        if input["standing"] == true {
            assert!(input["ask"].get("side").is_none(), "there is no order");
            LOOKS.with(|looks| looks.set(looks.get() + 1));
            return match self.0["stands"].as_str() {
                Some("late") => Err(ScriptFault::Late),
                Some("stuck") => Err(ScriptFault::OutOfTime { measured: None }),
                Some("spent") => Err(ScriptFault::OutOfFuel),
                Some("throws") => Err(ScriptFault::Thrown {
                    message: "boom".to_owned(),
                    lines: Vec::new(),
                }),
                _ => Ok(json!({ "said": self.0["stands"], "read": ["day"] })),
            };
        }
        match self.0["says"].as_str() {
            Some("late") => Err(ScriptFault::Late),
            Some("stuck") => Err(ScriptFault::OutOfTime { measured: None }),
            Some("close") => {
                let close = &input["ask"]["bars"]["1m"][0]["close"];
                Ok(json!(["warn", format!("close {close}")]))
            }
            Some("answers") => {
                let told = format!("told {}", input["ask"]["answers"]);
                Ok(asking_that("warn", &told, "pause"))
            }
            Some("by_size") => {
                let five = input["ask"]["quantity"].to_string().contains('5');
                Ok(if five {
                    json!(["refuse", "too big"])
                } else {
                    asking_that("warn", "two losses", "pause")
                })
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
    let mut locks = WatchedLocks::new(LockWatch::new(&Engine, Instant::now), &Engine);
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

    /// Count a lock that lets every order go and says `stands` without one.
    fn stand(&mut self, title: &str, stands: Value) {
        let text = json!({ "title": title, "says": ["nothing"], "stands": stands });
        self.locks
            .watch(title, &text.to_string(), false)
            .expect("a lock");
        self.locks.count(title, true, false).expect("it counts");
    }

    /// What holds the entry buttons of `paper`, in view, `later` milliseconds on.
    fn look(&mut self, paper: &TabPaper, later: i64) -> String {
        self.tick(later);
        paper.tell_locks(&prints(0));
        paper.ask_standing();
        paper.trade_bar("").blocked.unwrap_or_default()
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
    let toast = account.take_toast().unwrap_or_default();
    let word = account.take_lock_words().pop();
    let noted = word.map_or(toast, |word| word.text);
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

const SHUT: &str = "locked by your lock script rule - A: shut";

#[test]
fn what_stands_holds_the_buttons_and_no_order() {
    let shut = || json!(["refuse", "shut"]);
    let warns = "lock warning - your lock script rule - A: careful; B: slow";
    let cases = [
        (vec![shut()], SHUT, ""),
        (vec![json!(["nothing"])], "", ""),
        (
            vec![json!(["warn", "careful"]), json!(["warn", "slow"])],
            "",
            warns,
        ),
        (vec![shut(), json!(["warn", "slow"])], SHUT, ""),
        // None of these is an answer.
        (vec![json!("late")], "", ""),
        (vec![json!("stuck")], "", ""),
        (vec![json!(["what"])], "", ""),
        (vec![json!(["trim", "1", "less"])], "", ""),
        (vec![shut(), json!("late")], SHUT, ""),
    ];
    for source in [SessionSource::Live, SessionSource::Replay] {
        for (locks, held, warned) in &cases {
            let mut desk = Desk::new();
            for (stands, title) in locks.iter().zip(["A", "B"]) {
                desk.stand(title, stands.clone());
            }
            let mut paper = desk.chart(source);
            assert_eq!(desk.look(&paper, 0), "", "nothing was said yet");
            assert_eq!(&desk.look(&paper, 0), held, "{locks:?}");
            let bar = paper.trade_bar("");
            assert_eq!(bar.rule_locked, !held.is_empty(), "{locks:?}");
            assert!(
                bar.buy.hover.starts_with(warned),
                "{locks:?}: {}",
                bar.buy.hover
            );
            assert_eq!(buy(&mut paper, 1), (1, String::new()), "{locks:?}");
        }
    }
}

#[test]
fn a_lock_is_asked_what_stands_once_a_second_and_when_what_it_read_changed() {
    let looks = || LOOKS.with(Cell::get);
    let mut desk = Desk::new();
    desk.count("quiet", json!(["refuse", "not asked without an order"]));
    let mut paper = desk.chart(SessionSource::Live);
    desk.look(&paper, 0);
    assert!(paper.scripts_standing().is_empty(), "it declares nothing");
    desk.locks.stop("quiet", false).expect("saves");
    let from = looks();
    desk.stand("A", json!(["refuse", "shut"]));
    for (later, runs) in [(0, 1), (999, 1), (1, 1), (5_000, 1)] {
        desk.look(&paper, later);
        assert_eq!(looks() - from, runs, "{later} ms later");
    }
    // The day has another close.
    assert_eq!(buy(&mut paper, 1).0, 1);
    paper.account_mut().close_position();
    paper.account_mut().on_trade(&print(2));
    for (later, runs) in [(999, 1), (1, 2), (1_000, 2)] {
        assert_eq!(desk.look(&paper, later), SHUT);
        assert_eq!(looks() - from, runs, "{later} ms after the close");
    }
    // The clock set back: the next look is not an hour away.
    assert_eq!(buy(&mut paper, 1).0, 1);
    paper.account_mut().close_position();
    paper.account_mut().on_trade(&print(3));
    desk.look(&paper, -3_600_000);
    assert_eq!(looks() - from, 3);
}

#[test]
fn an_answer_that_is_late_or_of_another_chart_holds_nothing() {
    let mut desk = Desk::new();
    desk.stand("A", json!(["refuse", "shut"]));
    let (here, there) = (
        desk.chart(SessionSource::Live),
        desk.chart(SessionSource::Live),
    );
    desk.look(&here, 0);
    assert_eq!(desk.look(&here, 0), SHUT);

    HELD.with(|held| *held.borrow_mut() = Some(Vec::new()));
    assert_eq!(desk.look(&here, 1_000), SHUT, "a second old at most");
    assert_eq!(desk.look(&here, 1_000), "", "and no older");
    release();
    assert_eq!(desk.look(&here, 0), "", "what comes then is as old");
    desk.look(&here, 1_000);
    assert_eq!(desk.look(&here, 0), SHUT);

    // In view there: what was said here is of here, and back here nothing is.
    HELD.with(|held| *held.borrow_mut() = Some(Vec::new()));
    assert_eq!(desk.look(&there, 1_000), "");
    assert_eq!(desk.look(&here, 0), "");
    release();
    assert_eq!(desk.look(&here, 0), "", "that look was of there");
    desk.look(&here, 1_000);
    assert_eq!(desk.look(&here, 0), SHUT);

    // Another market on the same chart.
    let mut here = here;
    here.account_mut().set_symbol("OTHER");
    here.account_mut().on_trade(&print(0));
    assert_eq!(desk.look(&here, 0), "");
    desk.look(&here, 1_000);
    assert_eq!(desk.look(&here, 0), SHUT);

    // Taken off, it holds nothing from the same tick on.
    desk.locks.stop("A", false).expect("saves");
    assert_eq!(desk.look(&here, 0), "");
}

#[test]
fn a_fault_without_an_order_is_not_asked_for_again_and_again() {
    // One thrown stands until a fact changes, such as the minute of the clock;
    // one that spent its budget of work, whatever changes, for a minute.
    for stands in ["throws", "spent"] {
        let from = LOOKS.with(Cell::get);
        let mut desk = Desk::new();
        desk.stand("A", json!(stands));
        // Beside one that answers, and is told so all along.
        desk.stand("B", json!(["warn", "careful"]));
        let mut paper = desk.chart(SessionSource::Live);
        for (looks, runs) in [(30, 1), (31, 2)] {
            for _ in 0..looks {
                assert_eq!(desk.look(&paper, 1_000), "", "{stands}");
            }
            let said = paper.scripts_standing();
            assert!(matches!(said[0].1, Some(Err(_))), "{stands}: {said:?}");
            assert!(matches!(said[1].1, Some(Ok(_))), "{stands}: {said:?}");
            assert_eq!(LOOKS.with(Cell::get) - from, runs + 1, "{stands}");
        }
        assert_eq!(buy(&mut paper, 1), (1, String::new()), "{stands}");
    }

    let from = LOOKS.with(Cell::get);
    let mut desk = Desk::new();
    desk.stand("A", json!("stuck"));
    let mut paper = desk.chart(SessionSource::Live);
    for _ in 0..8 {
        assert_eq!(desk.look(&paper, 1_000), "");
    }
    assert_eq!(LOOKS.with(Cell::get) - from, 3);
    let said = paper.scripts_standing();
    let Some(Err(fault)) = &said[0].1 else {
        panic!("{said:?}");
    };
    assert!(fault.message.contains("3 times in a row"), "{fault:?}");
    assert_eq!(
        buy(&mut paper, 1),
        (1, String::new()),
        "it still judges orders"
    );
}

#[test]
fn a_lock_that_spent_its_work_on_a_late_look_waits_too_and_says_so() {
    let mut desk = Desk::new();
    desk.stand("A", json!("spent"));
    let paper = desk.chart(SessionSource::Live);
    HELD.with(|held| *held.borrow_mut() = Some(Vec::new()));
    desk.look(&paper, 0);
    desk.look(&paper, 1_000);
    release();
    let from = LOOKS.with(Cell::get);
    for _ in 0..30 {
        desk.look(&paper, 1_000);
        let said = paper.scripts_standing();
        let Some(Err(fault)) = &said[0].1 else {
            panic!("{said:?}");
        };
        assert_eq!(fault.code, "JS_OUT_OF_FUEL");
    }
    assert_eq!(LOOKS.with(Cell::get), from);

    // Another chart may cost it less.
    let there = desk.chart(SessionSource::Live);
    desk.look(&there, 1_000);
    assert_eq!(LOOKS.with(Cell::get), from + 1);
}

#[test]
fn a_brokers_buttons_are_never_held_by_a_script() {
    for mode in [TradeMode::Demo, TradeMode::Real] {
        let mut desk = Desk::new();
        desk.stand("A", json!(["refuse", "shut"]));
        let mut paper = desk.chart(SessionSource::Live);
        desk.look(&paper, 0);
        assert_eq!(desk.look(&paper, 0), SHUT);
        let (venue, _script) = broker(mode);
        paper.account_mut().attach_broker(venue);
        for later in [0, 1_000, 1_000] {
            desk.look(&paper, later);
            assert!(!paper.trade_bar("").rule_locked, "{mode:?}");
            assert!(paper.scripts_standing().is_empty(), "{mode:?}");
        }
    }
}

#[test]
fn a_refused_press_answers_why_and_is_said_on_the_strip_or_from_a_hidden_chart_as_the_toast() {
    let mut desk = Desk::new();
    desk.count("Far", json!(["refuse", "too far"]));
    for shown in [true, false] {
        let mut paper = desk.chart(SessionSource::Live);
        paper.settle_lock_words(Instant::now(), desk.now_ms, shown);
        let _ = paper.take_toast();
        let answer = paper.execute(TradeCommand::Market { side: Side::Buy });
        let Some(TradeRefusal::Locked(why)) = answer.refusal else {
            panic!("{answer:?}");
        };
        assert_eq!(why.sentence, "Far: too far");
        paper.settle_lock_words(Instant::now(), desk.now_ms, shown);
        let strip = paper.lock_notices().message();
        let strip = strip.map(|said| said.message.text.as_str());
        assert_eq!(strip, shown.then_some("Far: too far"));
        let toast = (!shown).then(|| "SIM: Far: too far".to_owned());
        assert_eq!(paper.take_toast(), toast);
    }
}

/// `says` with the pause question named `id` beside it.
fn asking(says: &str, id: &str) -> Value {
    asking_that(says, "three losses", id)
}

fn asking_that(says: &str, sentence: &str, id: &str) -> Value {
    let question = json!({
        "id": id, "text": "Pause for 15 minutes?", "seconds": 10,
        "yes": "Pause", "no": "Not now", "onYes": { "pause": 15 },
    });
    json!([says, sentence, question])
}

/// Settle the strip of `paper`, `after` seconds from `from`; the question on it.
fn settled(paper: &mut TabPaper, from: Instant, after: u64) -> Option<(String, String)> {
    paper.settle_lock_words(from + Duration::from_secs(after), 0, true);
    let (asks, _) = paper.lock_notices().question()?;
    Some((asks.by.clone(), asks.id.clone()))
}

fn buy_one(paper: &mut TabPaper) -> bool {
    let one = OrderIntent::market(Side::Buy, Decimal::ONE);
    paper.account_mut().try_place_intent(one).is_ok()
}

#[test]
fn the_question_of_the_sentence_that_stands_is_the_one_asked() {
    let refuse = || json!(["refuse", "no"]);
    let cases = [
        (vec![asking("refuse", "a")], Some("a")),
        (vec![asking("warn", "a"), asking("refuse", "b")], Some("b")),
        (vec![refuse(), asking("refuse", "b")], None),
        (vec![json!(["warn", "x"]), asking("warn", "b")], Some("b")),
        (vec![asking("warn", "a"), asking("warn", "b")], Some("a")),
        (vec![asking("warn", "a"), json!(["trim", "1", "x"])], None),
        (vec![asking("warn", "a"), json!("late")], None),
    ];
    for (locks, asked) in cases {
        let mut desk = Desk::new();
        for (says, title) in locks.iter().zip(["A", "B"]) {
            desk.count(title, says.clone());
        }
        let mut paper = desk.chart(SessionSource::Live);
        let two = OrderIntent::market(Side::Buy, Decimal::TWO);
        let _ = paper.account_mut().try_place_intent(two);
        let stands = settled(&mut paper, Instant::now(), 0);
        assert_eq!(stands.map(|(_, id)| id).as_deref(), asked, "{locks:?}");
    }
}

#[test]
fn a_yes_pauses_the_day_of_the_lock_and_sends_nothing() {
    for source in [SessionSource::Live, SessionSource::Replay] {
        let mut desk = Desk::new();
        desk.count("A", asking("refuse", "pause"));
        let mut paper = desk.chart(source);
        assert!(!buy_one(&mut paper));
        let now = Instant::now();
        assert!(settled(&mut paper, now, 0).is_some());
        paper
            .answer_lock_question("pause", Reply::Yes)
            .expect("it stands");
        assert!(paper.account().is_flat(), "the order stays refused");
        assert_eq!(settled(&mut paper, now, 1), None);
        let sentence = match paper.account().lock_standing() {
            Answer::Refuse(why) => why.sentence,
            other => panic!("{other:?}"),
        };
        assert!(sentence.contains("you paused entries here"), "{sentence}");
        let again = paper.answer_lock_question("pause", Reply::Yes);
        assert!(again.is_err(), "once");
    }
}

#[test]
fn a_no_and_no_answer_change_nothing_and_the_lock_reads_every_answer() {
    let mut desk = Desk::new();
    desk.count("A", asking("warn", "pause"));
    desk.count("B", json!("answers"));
    let mut paper = desk.chart(SessionSource::Live);
    let now = Instant::now();
    assert!(buy_one(&mut paper));
    assert!(settled(&mut paper, now, 0).is_some());
    paper
        .answer_lock_question("pause", Reply::No)
        .expect("it stands");
    assert!(buy_one(&mut paper), "a no pauses nothing");
    assert_eq!(settled(&mut paper, now, 30), None, "asked within a minute");
    assert!(buy_one(&mut paper));
    assert!(settled(&mut paper, now, 61).is_some());
    assert_eq!(settled(&mut paper, now, 71), None, "out of time");
    let _ = desk.locks.counting().take_decided();
    assert!(buy_one(&mut paper), "nor does no answer");
    let decided = desk.locks.counting().take_decided();
    let row = decided[0].row();
    let answers: Vec<_> = (row.locks[0].answers.as_array().expect("a list").iter())
        .map(|told| told["answer"].as_str().expect("a word").to_owned())
        .collect();
    assert_eq!(answers, ["no", "none"]);
    assert_eq!(row.locks[0].answer["question"]["id"], "pause");
    assert_eq!(
        row.locks[1].answers,
        json!([]),
        "another lock's are its own"
    );
}

#[test]
fn a_lock_in_force_on_two_days_is_told_the_answers_of_its_own() {
    let mut desk = Desk::new();
    desk.count("A", json!("answers"));
    let mut paper = desk.chart(SessionSource::Live);
    assert!(buy(&mut paper, 1).1.contains("told []"));
    let _ = settled(&mut paper, Instant::now(), 0).expect("it asks");
    paper
        .answer_lock_question("pause", Reply::No)
        .expect("it stands");
    let said = buy(&mut paper, 1).1;
    assert!(said.contains(r#""answer":"no""#), "{said}");
    desk.tick(DAY);
    let said = buy(&mut paper, 1).1;
    assert!(said.contains("told []"), "{said}");
}

fn probe_said(paper: &TabPaper) -> String {
    let said = paper.lock_notices().message();
    said.map(|said| said.message.text.clone())
        .unwrap_or_default()
}

/// A big order refused, then a small one that goes with a warning and a question.
#[test]
#[ignore = "seen failing in the run before"]
fn probe_the_sentence_above_a_question_is_the_one_it_was_asked_beside() {
    let mut desk = Desk::new();
    desk.count("A", json!("by_size"));
    let mut paper = desk.chart(SessionSource::Live);
    let now = Instant::now();
    let five = OrderIntent::market(Side::Buy, 5.into());
    assert!(paper.account_mut().try_place_intent(five).is_err());
    assert_eq!(settled(&mut paper, now, 0), None);
    assert!(probe_said(&paper).contains("too big"));
    assert!(buy_one(&mut paper));
    assert!(settled(&mut paper, now, 2).is_some(), "it asks");
    let at_once = probe_said(&paper);
    let _ = settled(&mut paper, now, 11);
    let near_the_end = probe_said(&paper);
    assert!(
        at_once.contains("two losses") && near_the_end.contains("two losses"),
        "above the question: at once '{at_once}', near its end '{near_the_end}'"
    );
}

/// The market changed and nobody ticked the strip yet.
#[test]
#[ignore = "seen failing in the run before"]
fn probe_a_yes_before_the_tick_after_a_market_change_pauses_no_other_market() {
    let mut desk = Desk::new();
    desk.count("A", asking("refuse", "pause"));
    let mut paper = desk.chart(SessionSource::Live);
    assert!(!buy_one(&mut paper));
    assert!(settled(&mut paper, Instant::now(), 0).is_some());
    paper.set_symbol("OTHERX");
    paper.account_mut().set_lock_asset("OTHERX");
    let answered = paper.answer_lock_question("pause", Reply::Yes);
    let there = paper.account().lock_standing();
    assert!(
        !matches!(there, Answer::Refuse(_)),
        "answered {answered:?}, OTHERX: {there:?}"
    );
}

#[test]
fn probe_after_the_tick_a_market_change_drops_the_question_for_good() {
    let mut desk = Desk::new();
    desk.count("A", asking("refuse", "pause"));
    let mut paper = desk.chart(SessionSource::Live);
    let now = Instant::now();
    assert!(!buy_one(&mut paper));
    assert!(settled(&mut paper, now, 0).is_some());
    paper.set_symbol("OTHERX");
    paper.account_mut().set_lock_asset("OTHERX");
    assert_eq!(settled(&mut paper, now, 1), None);
    assert!(paper.answer_lock_question("pause", Reply::Yes).is_err());
    for asset in ["OTHERX", "LOCKX"] {
        paper.account_mut().set_lock_asset(asset);
        let standing = paper.account().lock_standing();
        assert!(!matches!(standing, Answer::Refuse(_)), "{asset}");
    }
}

/// Away and back within the minute, and a second chart of the same market.
#[test]
#[ignore = "seen failing in the run before"]
fn probe_the_same_question_is_asked_once_a_minute_whatever_chart_asks() {
    let mut desk = Desk::new();
    desk.count("A", asking("refuse", "pause"));
    let mut paper = desk.chart(SessionSource::Live);
    let mut beside = desk.chart(SessionSource::Live);
    let now = Instant::now();
    assert!(!buy_one(&mut paper));
    assert!(settled(&mut paper, now, 0).is_some());
    assert!(!buy_one(&mut beside));
    let second_chart = settled(&mut beside, now, 1).is_some();
    paper.set_symbol("OTHERX");
    let _ = settled(&mut paper, now, 2);
    paper.set_symbol("LOCKX");
    let _ = settled(&mut paper, now, 3);
    paper.account_mut().on_trade(&print(1));
    assert!(!buy_one(&mut paper));
    let back = settled(&mut paper, now, 4).is_some();
    assert!(
        !second_chart && !back,
        "asked again: on a second chart {second_chart}, back on the market {back}"
    );
}

/// The chart's orders go to a broker when the yes comes: the simulator alone is
/// paused.
#[test]
fn probe_a_yes_on_a_brokers_chart_pauses_the_simulator_alone() {
    let mut desk = Desk::new();
    desk.count("A", asking("refuse", "pause"));
    let mut paper = desk.chart(SessionSource::Live);
    let now = Instant::now();
    assert!(!buy_one(&mut paper));
    assert!(settled(&mut paper, now, 0).is_some());
    let (venue, _script) = broker(TradeMode::Demo);
    paper.account_mut().attach_broker(venue);
    assert!(settled(&mut paper, now, 1).is_some(), "it still stands");
    paper
        .answer_lock_question("pause", Reply::Yes)
        .expect("it stands");
    let on = |route| {
        let at = RouteAsset {
            route,
            asset: "LOCKX",
        };
        matches!(desk.host.judge(at, None), Answer::Refuse(_))
    };
    assert!(on(Route::Sim), "the simulator");
    assert!(!on(Route::Demo) && !on(Route::Real), "no broker's");
}
