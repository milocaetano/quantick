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
use crate::lock_watch::tests::most;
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
    /// The engine loads nothing.
    static DOWN: Cell<bool> = const { Cell::new(false) };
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
        if DOWN.get() {
            return Err(ScriptFault::OutOfMemory);
        }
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
                "inputs": [{
                    "type": "int", "title": "Most", "default": "3", "perAsset": true,
                    "looser": self.0["looser"], "key": self.0["key"],
                }],
            }));
        }
        let most = format!("most {}", input["inputs"]["Most"]);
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
                Some("most") => Ok(json!({ "said": ["refuse", most], "read": ["day"] })),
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
            Some("most") => Ok(json!(["warn", most])),
            _ => Ok(self.0["says"].clone()),
        }
    }
}

/// A lock titled `title` that answers `says`.
fn text(title: &str, says: Value) -> String {
    json!({ "title": title, "says": says }).to_string()
}

/// The lock A that answers `says`, whose input is looser as it grows.
fn looser_up(says: &str) -> String {
    json!({ "title": "A", "says": says, "looser": "up" }).to_string()
}

struct Desk {
    dir: ScratchDir,
    locks: WatchedLocks,
    host: LockHandle,
    now_ms: i64,
    zone: TzOffset,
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
            zone: TzOffset::default(),
        };
        desk.tick(0);
        desk
    }

    /// `later` milliseconds on, one tick.
    fn tick(&mut self, later: i64) {
        self.now_ms += later;
        let zone = self.zone;
        let date = CivilDate::from_ms(self.now_ms, zone);
        let time = ClockTime::from_ms(self.now_ms, zone);
        self.host.tell(self.now_ms, date, time);
        self.locks
            .counting()
            .follow_live(&self.host, self.now_ms, zone);
        self.locks.tick(self.now_ms);
    }

    fn restart(&mut self) {
        self.locks = list(&self.dir);
        self.tick(0);
    }

    /// Have a lock known as `title` answer `says`, and count.
    fn count(&mut self, title: &str, says: Value) {
        self.locks
            .watch(title, &text(title, says), None, None, false)
            .expect("a lock");
        self.locks.count(title, true, false).expect("it counts");
    }

    /// Have the lock A of `text` count.
    fn count_text(&mut self, text: &str) {
        self.locks
            .watch("A", text, None, None, false)
            .expect("a lock");
        self.locks.count("A", true, false).expect("it counts");
    }

    /// Count a lock that lets every order go and says `stands` without one.
    fn stand(&mut self, title: &str, stands: Value) {
        let text = json!({ "title": title, "says": ["nothing"], "stands": stands });
        self.locks
            .watch(title, &text.to_string(), None, None, false)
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
            locks.watch("A", &newer, None, None, false).expect("a lock");
        }),
        ("other inputs", |locks| {
            locks.set_inputs("A", &most(7), false).expect("listed");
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
        let three = most(3);
        desk.locks.set_inputs("A", &three, false).expect("listed");
        assert!(!desk.locks.counting().waits("A"), "{name}");
    }

    desk.locks.stop("A", false).expect("saves");
    desk.tick(DAY);
    assert!(desk.in_force().is_empty(), "the next session date");
    assert!(!desk.locks.counting().waits("A"));
    assert_eq!(buy(&mut paper, 1).0, 1);
}

/// An order asks every row that fits its asset, and no other.
#[test]
fn each_chart_asks_the_rows_of_its_own_asset() {
    let mut desk = Desk::new();
    let text = json!({ "title": "A", "says": "most", "stands": "most" }).to_string();
    let why = (desk.locks.watch("A", &text, None, Some("BTC"), false)).map(|_| ());
    let why = why.expect_err("no chart traded it").to_string();
    assert!(why.contains("no chart traded \"BTC\""), "{why}");
    desk.locks.trades("BTC");
    for asset in [Some("BTC"), None] {
        let row = desk.locks.watch("A", &text, None, asset, false);
        let row = row.expect("a lock").0.id.clone();
        desk.locks.count(&row, true, false).expect("it counts");
    }
    (desk.locks.set_inputs("A@BTC", &most(9), false)).expect("listed");
    // The values of each, also after a restart; the other row's follows alone.
    for (restarted, every) in [(false, 3), (true, 4)] {
        if restarted {
            desk.restart();
            (desk.locks.set_inputs("A", &most(every), false)).expect("listed");
        }
        let (live, replay) = (SessionSource::Live, SessionSource::Replay);
        let charts = [("LOCKX", live), ("BTC", live), ("BTC", replay), ("", live)];
        let mut charts = charts.map(|(asset, source)| {
            let mut paper = desk.chart(source);
            paper.account_mut().set_lock_asset(asset);
            paper
        });
        let [win, btc, played, none] = &mut charts;
        let every = format!("most {every}");
        for (paper, most) in [(&*win, every.as_str()), (&*btc, "A (BTC): ")] {
            desk.look(paper, 1_000);
            let held = desk.look(paper, 0);
            assert!(held.contains(most), "{held}");
        }
        for _ in 0..2 {
            let said = buy(win, 1).1;
            assert!(said.contains(&every) && !said.contains("BTC"), "{said}");
            assert!(buy(btc, 1).1.contains("A (BTC): "));
            assert!(buy(played, 1).1.contains("A (BTC): "));
        }
        let _ = desk.locks.counting().take_decided();
        assert_eq!(buy(none, 1).0, 0, "it could be BTC");
        let decided = desk.locks.counting().take_decided();
        let unasked = decided[0]
            .locks
            .iter()
            .find_map(|one| one.answer.as_ref().err());
        let unasked = unasked.expect("the row of one asset").to_string();
        assert!(unasked.contains("named no asset yet"), "{unasked}");
        for paper in [win, btc] {
            paper.account_mut().close_position();
            paper.account_mut().on_trade(&print(2));
        }
        drop(charts);
        desk.tick(DAY);
    }
}

#[test]
fn a_list_from_before_names_waits_for_nothing_on_a_traded_day() {
    let mut desk = Desk::new();
    let mut paper = desk.chart(SessionSource::Live);
    desk.count("A", json!(["nothing"]));
    assert_eq!(buy(&mut paper, 1).0, 1);
    let path = desk.dir.join(FILE);
    let written = std::fs::read_to_string(&path).expect("kept");
    let named = "names = [\"Most\"]\n";
    assert!(written.contains(named), "{written}");
    std::fs::write(&path, written.replace(named, "")).expect("writes");
    desk.restart();
    let _open = desk.chart(SessionSource::Live);
    desk.locks
        .watch("B", &text("B", json!(["nothing"])), None, None, false)
        .expect("a lock");
    assert!(!desk.locks.counting().waits("A"));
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
    desk.locks
        .watch("M", &one_more, None, None, false)
        .expect("a lock");
    let refused = desk.locks.count("M", true, false);
    assert!(matches!(refused, Err(WatchRefusal::TooManyToday)));
    assert_eq!(desk.in_force().len(), MAX_WATCHED);
}

/// The number the lock said to an order on `chart`, which is flat again then.
fn asked_most(chart: &mut TabPaper, case: &str) -> i64 {
    let (_, said) = buy(chart, 1);
    chart.account_mut().close_position();
    chart.account_mut().on_trade(&print(2));
    let number = said.split("most ").nth(1).and_then(|said| said.get(..1));
    let number = number.unwrap_or_else(|| panic!("{case}: {said}"));
    number.parse().expect("a number")
}

/// The number an order on `chart` goes by, as the list says it: the wanted one
/// where it names no other.
fn told_most(desk: &Desk, chart: &TabPaper) -> i64 {
    let (chart, day) = chart.counted_at().expect("it is asked about");
    let in_force = chart.in_force(&day);
    let wanted = &desk.locks.watch.locks()[0];
    let still = desk.locks.still("A", &in_force);
    let inputs = still.map_or(&wanted.inputs, |(_, inputs)| inputs);
    match inputs.values.as_slice() {
        [quantick_indicators::InputValue::Int(most)] => *most,
        other => panic!("{other:?}"),
    }
}

/// Each way a value may go, whoever sets it, on each kind of
/// day, live and on a recording.
#[test]
fn a_tighter_input_counts_at_once_and_a_looser_one_waits() {
    // What `looser` says, the value asked for instead of 5, whether it loosens.
    let ways = [
        (json!("up"), 4, false),
        (json!("up"), 6, true),
        (json!("down"), 6, false),
        (json!("down"), 4, true),
        (Value::Null, 4, true),
        (Value::Null, 6, true),
    ];
    let elsewhere = RouteAsset {
        route: Route::Sim,
        asset: "ELSEWHERE",
    };
    for (looser, asked, loosens) in &ways {
        for (by_agent, day) in [false, true]
            .into_iter()
            .flat_map(|by| ["quiet", "traded", "locked"].map(|day| (by, day)))
        {
            let case = format!("{looser} to {asked}, agent {by_agent}, {day}");
            let mut desk = Desk::new();
            let text = json!({ "title": "A", "says": "most", "looser": looser });
            (desk.locks.watch("A", &text.to_string(), None, None, false)).expect("a lock");
            (desk.locks.set_inputs("A", &most(5), false)).expect("listed");
            desk.locks.count("A", true, false).expect("it counts");
            let mut charts =
                [SessionSource::Live, SessionSource::Replay].map(|source| desk.chart(source));
            for chart in &mut charts {
                match day {
                    "traded" => assert_eq!(asked_most(chart, &case), 5, "{case}"),
                    "locked" => (chart.account_mut().trading_lock().expect("one"))
                        .lock_now(elsewhere)
                        .expect("a date is told"),
                    _ => {}
                }
            }
            desk.tick(1);
            let change = most(*asked);
            (desk.locks.set_inputs("A", &change, by_agent)).expect("listed");
            let waits = *loosens && (by_agent || day != "quiet");
            let now = if waits { 5 } else { *asked };
            assert_eq!(desk.locks.counting().waits("A"), waits, "{case}");
            let [live, played] = &mut charts;
            assert_eq!(told_most(&desk, played), now, "{case}, on a recording");
            assert_eq!(told_most(&desk, live), now, "{case}");
            assert_eq!(asked_most(played, &case), now, "{case}, on a recording");
            assert_eq!(asked_most(live, &case), now, "{case}");
            // As the file has it.
            desk.restart();
            assert_eq!(desk.locks.counting().waits("A"), waits, "{case}");
            let mut live = desk.chart(SessionSource::Live);
            assert_eq!(told_most(&desk, &live), now, "{case}, again");
            assert_eq!(asked_most(&mut live, &case), now, "{case}, again");
            desk.tick(DAY);
            let in_force = desk.locks.counting().in_force();
            assert!(desk.locks.still("A", &in_force).is_none(), "{case}");
            assert!(!desk.locks.counting().waits("A"), "{case}");
            assert_eq!(asked_most(&mut live, &case), *asked, "{case}, next day");
        }
    }
}

#[test]
fn what_an_agent_loosened_waits_until_the_trader_sets_it() {
    let mut desk = Desk::new();
    // A chart whose day is quiet.
    let _flat = desk.chart(SessionSource::Live);
    desk.count_text(&looser_up("most"));
    let mut undated = list(&desk.dir);
    let refused = undated.set_inputs("A", &most(7), true).map(|_| ());
    assert!(matches!(refused, Err(WatchRefusal::NoDate)));
    undated.set_inputs("A", &most(2), true).expect("tighter");
    drop(undated);

    desk.restart();
    let set = |desk: &mut Desk, value, by_agent| {
        let change = most(value);
        (desk.locks.set_inputs("A", &change, by_agent)).expect("listed");
        desk.tick(1);
        desk.locks.counting().waits("A")
    };
    assert!(set(&mut desk, 7, true));
    // The trader's other changes do not let it through, nor does a restart.
    desk.count("B", json!(["nothing"]));
    desk.restart();
    assert!(desk.locks.counting().waits("A"));
    desk.locks.stop("B", false).expect("saves");
    assert!(desk.locks.counting().waits("A"));
    assert!(set(&mut desk, 6, true), "looser than the 2 it had");
    assert!(!set(&mut desk, 1, true), "tighter");
    assert!(set(&mut desk, 2, true), "looser than the 1 it has");
    assert!(!set(&mut desk, 2, false), "his own, on a quiet day");
    let mut live = desk.chart(SessionSource::Live);
    assert_eq!(asked_most(&mut live, "his"), 2);
}

type Around = fn(&mut WatchedLocks);

/// #2819: the ways an agent had its 9 count on a quiet day with 4 in force.
const AROUND: [(&str, Around); 6] = [
    ("stopped and watched again", |locks| {
        assert!(locks.stop("A", true).expect("saves"));
        (locks.watch("A", &looser_up("most"), None, None, true)).expect("a lock");
        (locks.set_inputs("A", &most(9), true)).expect("listed");
        locks.count("A", true, true).expect("listed");
    }),
    ("off and on", |locks| {
        (locks.set_inputs("A", &most(9), true)).expect("listed");
        locks.count("A", false, true).expect("listed");
        locks.count("A", true, true).expect("listed");
    }),
    ("set while off", |locks| {
        locks.count("A", false, true).expect("listed");
        (locks.set_inputs("A", &most(9), true)).expect("listed");
        locks.count("A", true, true).expect("listed");
    }),
    ("the other way round", |locks| {
        let turned = looser_up("most").replace("\"up\"", "\"down\"");
        locks.watch("A", &turned, None, None, true).expect("a lock");
        (locks.set_inputs("A", &most(9), true)).expect("listed");
    }),
    ("only stopped", |locks| {
        assert!(locks.stop("A", true).expect("saves"));
    }),
    ("another text", |locks| {
        let nothing = text("A", json!(["nothing"]));
        locks
            .watch("A", &nothing, None, None, true)
            .expect("a lock");
    }),
];

/// A desk on a quiet day with 4 in force at A, and its live chart.
fn four_in_force() -> (Desk, TabPaper) {
    let mut desk = Desk::new();
    let live = desk.chart(SessionSource::Live);
    desk.count_text(&looser_up("most"));
    (desk.locks.set_inputs("A", &most(4), false)).expect("listed");
    desk.tick(1);
    (desk, live)
}

#[test]
fn an_agent_gets_round_no_wait_on_a_quiet_day() {
    for (name, around) in AROUND {
        for restarted in [false, true] {
            let (mut desk, mut live) = four_in_force();
            around(&mut desk.locks);
            desk.tick(1);
            if restarted {
                desk.restart();
                live = desk.chart(SessionSource::Live);
            }
            assert!(desk.locks.counting().waits("A"), "{name}, {restarted}");
            let mut played = desk.chart(SessionSource::Replay);
            assert_eq!(asked_most(&mut played, name), 4, "{name}, on a recording");
            assert_eq!(asked_most(&mut live, name), 4, "{name}, {restarted}");
            desk.tick(DAY);
            assert!(!desk.locks.counting().waits("A"), "{name}: the next date");
        }
    }
}

/// The ways the trader would loosen a held row by hand.
const HELD_AROUND: [(&str, Around); 5] = [
    ("off", |locks| {
        locks.count("A", false, false).expect("listed");
    }),
    ("stopped twice", |locks| {
        assert!(locks.stop("A", false).expect("saves"));
        assert!(!locks.stop("A", false).expect("nothing more"));
    }),
    ("stopped and added again", |locks| {
        assert!(locks.stop("A", false).expect("saves"));
        let nothing = text("A", json!(["nothing"]));
        (locks.watch("A", &nothing, Some("A"), None, false)).expect("a lock");
        (locks.set_inputs("A", &most(9), false)).expect("listed");
        locks.hold("A", false).expect("held still");
        locks.count("A", false, false).expect("listed");
    }),
    ("a looser input", |locks| {
        (locks.set_inputs("A", &most(9), false)).expect("listed");
    }),
    ("another text", |locks| {
        let nothing = text("A", json!(["nothing"]));
        (locks.watch("A", &nothing, None, None, false)).expect("a lock");
    }),
];

#[test]
fn a_held_row_only_gets_stricter_until_the_next_session_date() {
    for (name, around) in HELD_AROUND {
        let (mut desk, _) = four_in_force();
        desk.locks.hold("A", false).expect("held");
        around(&mut desk.locks);
        desk.tick(1);
        desk.restart();
        desk.locks.stop("A", false).expect("saves");
        assert!(desk.locks.held("A"), "{name}");
        let mut live = desk.chart(SessionSource::Live);
        assert_eq!(asked_most(&mut live, name), 4, "{name}");
        desk.tick(DAY);
        assert!(!desk.locks.held("A"), "{name}: the next date");
        assert!(desk.in_force().is_empty(), "{name}: the next date");
    }
    // Held as it starts to count; a tighter value still counts at once.
    let mut desk = Desk::new();
    (desk.locks.watch("A", &looser_up("most"), None, None, false)).expect("a lock");
    let by_agent = desk.locks.hold("A", true);
    assert!(matches!(by_agent, Err(WatchRefusal::HoldByAgent)));
    assert!(!desk.locks.held("A") && desk.in_force().is_empty());
    desk.locks.hold("A", false).expect("held");
    let mut live = desk.chart(SessionSource::Live);
    (desk.locks.set_inputs("A", &most(2), false)).expect("tighter");
    assert!(!desk.locks.counting().waits("A"), "tighter");
    (desk.locks.set_inputs("A", &most(3), false)).expect("listed");
    assert_eq!(asked_most(&mut live, "back"), 2);
    // No date is told yet, so there is none to hold it to.
    let dir = ScratchDir::new("undated-hold");
    let mut undated = list(&dir);
    (undated.watch("A", &looser_up("most"), None, None, false)).expect("a lock");
    let refused = undated.hold("A", false);
    assert!(matches!(refused, Err(WatchRefusal::NoDate)));
    assert!(!undated.held("A") && undated.counting().in_force().is_empty());
}

/// Whatever the agent did before, his hand counts at once; what is left of the
/// agent's still waits.
#[test]
fn the_traders_hand_ends_what_an_agent_left_waiting() {
    for (name, around) in AROUND {
        let (mut desk, _live) = four_in_force();
        around(&mut desk.locks);
        desk.tick(1);
        assert!(desk.locks.stop("A", false).expect("saves"), "{name}");
        assert!(desk.in_force().is_empty(), "{name}: stopped by hand");
        assert!(!desk.locks.counting().waits("A"), "{name}");
    }
    let (mut desk, _live) = four_in_force();
    let turned = looser_up("most").replace("\"title\":\"A\"", "\"title\":\"A2\"");
    desk.locks
        .watch("A", &turned, None, None, true)
        .expect("a lock");
    (desk.locks.set_inputs("A", &most(7), false)).expect("listed");
    desk.tick(1);
    assert_eq!(desk.in_force(), ["A"], "the agent's text waits");
    let (_, inputs) = &desk.locks.counting().in_force()[0]
        .loaded
        .clone()
        .expect("loads");
    assert_eq!(inputs.values, [InputValue::Int(7)], "his looser value");
    desk.restart();
    let mut live = desk.chart(SessionSource::Live);
    assert_eq!(asked_most(&mut live, "his"), 7);
}

/// A recording of a quiet day goes by the live chart's value after a round trip
/// on a day with a trade, also once the trader changed another lock.
#[test]
fn a_recording_goes_by_what_an_agent_left_waiting_on_a_traded_day() {
    for (name, around) in AROUND {
        let (mut desk, mut live) = four_in_force();
        assert_eq!(asked_most(&mut live, name), 4);
        around(&mut desk.locks);
        desk.count("B", json!(["nothing"]));
        desk.tick(1);
        let mut played = desk.chart(SessionSource::Replay);
        assert_eq!(asked_most(&mut played, name), 4, "{name}");
        assert_eq!(asked_most(&mut live, name), 4, "{name}");
    }
}

/// The date an agent's change waits for comes no earlier by another time zone,
/// chosen before the change or after it.
#[test]
fn a_time_zone_brings_an_agents_value_no_nearer() {
    let ahead = TzOffset::new(14 * 60);
    let nearer = TzOffset::new(9 * 60);
    let hour = 3_600_000;
    for (name, before, after) in [
        ("after", None, Some(ahead)),
        ("before", Some(nearer), None),
        ("over midnight before", Some(ahead), None),
        ("back and ahead", Some(TzOffset::new(-12 * 60)), Some(ahead)),
    ] {
        for restarted in [false, true] {
            let (mut desk, _live) = four_in_force();
            if let Some(zone) = before {
                desk.zone = zone;
                desk.tick(1);
                if restarted {
                    desk.restart();
                }
            }
            (desk.locks.set_inputs("A", &most(9), true)).expect("listed");
            if let Some(zone) = after {
                desk.zone = zone;
            }
            desk.tick(1);
            if restarted {
                desk.restart();
            }
            // From noon to a little before midnight, where the day began.
            for passed in [0, 4, 7] {
                desk.tick(passed * hour);
                let case = format!("{name}, {restarted}, {passed}");
                assert!(desk.locks.counting().waits("A"), "{case}");
                let in_force = desk.locks.counting().in_force();
                let (_, inputs) = in_force[0].loaded.as_ref().expect("loads");
                assert_eq!(inputs.values, [InputValue::Int(4)], "{case}");
            }
            desk.tick(2 * DAY);
            assert!(!desk.locks.counting().waits("A"), "{name}: later");
        }
    }
}

/// The later of the two days is kept: the one the agent's last change ends on,
/// and the one a time zone told since then does.
#[test]
fn a_restart_keeps_the_latest_end_of_the_day() {
    let hour = 3_600_000;
    let (mut desk, _live) = four_in_force();
    (desk.locks.set_inputs("A", &most(3), true)).expect("listed");
    for zone in [-3, 9] {
        desk.zone = TzOffset::new(zone * 60);
        desk.tick(1);
    }
    desk.restart();
    (desk.locks.set_inputs("A", &most(9), true)).expect("listed");
    // An hour past the midnight of the first zone, two before the second's.
    desk.tick(13 * hour);
    assert!(desk.locks.counting().waits("A"));
    desk.tick(2 * DAY);
    assert!(!desk.locks.counting().waits("A"));
}

/// A traded day keeps the text that counts. A value set in the edited one counts
/// today where it is tighter, and nothing the agent loosened slips through a
/// quiet day's edit that gives the input its first key.
#[test]
fn an_edited_text_that_waits_lets_a_tighter_value_through() {
    let mut desk = Desk::new();
    let mut live = desk.chart(SessionSource::Live);
    desk.count_text(&looser_up("most"));
    (desk.locks.set_inputs("A", &most(5), false)).expect("listed");
    assert_eq!(asked_most(&mut live, "first"), 5);
    let edited = looser_up("most").replace("\"title\":\"A\"", "\"title\":\"A2\"");
    (desk.locks.watch("A", &edited, None, None, false)).expect("a lock");
    for (value, now) in [(8, 5), (4, 4), (6, 4), (2, 2)] {
        (desk.locks.set_inputs("A", &most(value), false)).expect("listed");
        desk.tick(1);
        assert_eq!(told_most(&desk, &live), now, "{value}");
        assert_eq!(asked_most(&mut live, "edited"), now, "{value}");
        assert_eq!(desk.in_force(), ["A"], "the text waits");
        assert!(desk.locks.counting().waits("A"));
    }
    desk.tick(DAY);
    assert_eq!(desk.in_force(), ["A2"]);
    assert_eq!(asked_most(&mut live, "next day"), 2);
}

#[test]
fn an_agents_looser_value_still_waits_under_the_inputs_first_key() {
    let mut desk = Desk::new();
    let _flat = desk.chart(SessionSource::Live);
    desk.count_text(&looser_up("most"));
    (desk.locks.set_inputs("A", &most(9), true)).expect("listed");
    let keyed = json!({ "title": "A", "says": "most", "looser": "up", "key": "most" });
    (desk.locks.watch("A", &keyed.to_string(), None, None, false)).expect("a lock");
    desk.tick(1);
    assert!(desk.locks.counting().waits("A"));
    let in_force = desk.locks.counting().in_force();
    let (_, inputs) = in_force[0].loaded.as_ref().expect("loads");
    assert_eq!(inputs.values, [InputValue::Int(3)]);
}

#[test]
fn an_agents_looser_value_still_waits_after_a_start_that_loaded_nothing() {
    let mut desk = Desk::new();
    let _flat = desk.chart(SessionSource::Live);
    desk.count_text(&looser_up("most"));
    (desk.locks.set_inputs("A", &most(9), true)).expect("listed");
    DOWN.set(true);
    desk.restart();
    desk.tick(1);
    DOWN.set(false);
    (desk.locks.watch("A", &looser_up("most"), None, None, false)).expect("a lock now");
    desk.tick(1);
    assert!(desk.locks.counting().waits("A"));
    let mut live = desk.chart(SessionSource::Live);
    assert_eq!(asked_most(&mut live, "after it loads"), 3);
}

/// The live day is traded and its input is the agent's: a recording goes by a
/// mix that is in neither list, made once.
#[test]
fn a_quiet_recording_keeps_the_engine_it_began() {
    let mut desk = Desk::new();
    desk.count_text(&looser_up("late"));
    let mut live = desk.chart(SessionSource::Live);
    let locked = RouteAsset {
        route: Route::Sim,
        asset: "ELSEWHERE",
    };
    desk.host.lock_now(locked).expect("a date is told");
    (desk.locks.set_inputs("A", &most(9), true)).expect("listed");
    // The trader's own change since: the recording no longer takes the live list.
    desk.count("B", json!(["nothing"]));
    let mut played = desk.chart(SessionSource::Replay);
    // Refused, so the recording's day stays quiet.
    let locks = [(); 2].map(|()| {
        assert_eq!(buy(&mut played, 1).0, 0);
        let mut decided = desk.locks.counting().take_decided();
        desk.tick(1);
        decided.remove(0).locks.remove(0)
    });
    assert_eq!(locks[0].inputs, Some(vec![InputValue::Int(3)]));
    assert!(Rc::ptr_eq(&locks[0].lock, &locks[1].lock));
    assert_eq!(buy(&mut live, 1).0, 0);
}

/// Off, removed or moved to another asset is looser: on a traded day each waits,
/// over a restart, and the row on its new asset counts at once.
#[test]
fn a_row_taken_off_or_moved_on_a_traded_day_stays_until_the_next() {
    for how in ["off", "removed", "moved"] {
        let mut desk = Desk::new();
        let _paper = desk.chart(SessionSource::Live);
        desk.locks.trades("LOCKX");
        desk.locks.trades("BTC");
        let text = text("A", json!(["refuse", "no"]));
        let row = desk.locks.watch("A", &text, None, Some("LOCKX"), false);
        row.expect("a lock");
        desk.locks.count("A@LOCKX", true, false).expect("it counts");
        desk.host
            .lock_now(RouteAsset {
                route: Route::Sim,
                asset: "ELSEWHERE",
            })
            .expect("a date is told");
        match how {
            "off" => desk.locks.count("A@LOCKX", false, false).expect("saves"),
            "removed" => assert!(desk.locks.stop("A@LOCKX", false).expect("saves")),
            _ => {
                let moved = (desk.locks).watch("A", &text, Some("A@LOCKX"), Some("BTC"), false);
                moved.expect("saves");
            }
        }
        let held = |desk: &Desk| -> Vec<String> {
            let in_force = desk.locks.counting().in_force().into_iter();
            in_force
                .map(|lock| lock.saved.asset.clone().unwrap_or_default())
                .collect()
        };
        let today: &[&str] = if how == "moved" {
            &["LOCKX", "BTC"]
        } else {
            &["LOCKX"]
        };
        for restarted in [false, true] {
            if restarted {
                desk.restart();
            }
            assert_eq!(held(&desk), today, "{how}, {restarted}");
            assert!(desk.locks.counting().waits("A@LOCKX"), "{how}");
            let mut live = desk.chart(SessionSource::Live);
            assert!(buy(&mut live, 1).1.contains("A (LOCKX): no"), "{how}");
        }
        desk.tick(DAY);
        assert_eq!(held(&desk), &today[1..], "{how}");
    }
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
fn a_brokers_order_a_lock_refused_is_never_sent() {
    for mode in [TradeMode::Demo, TradeMode::Real] {
        let mut desk = Desk::new();
        desk.count("A", json!(["refuse", "no"]));
        let mut paper = desk.chart(SessionSource::Live);
        let (venue, script) = broker(mode);
        paper.account_mut().attach_broker(venue);
        assert_eq!(buy(&mut paper, 1), (0, "A: no".to_owned()), "{mode:?}");
        desk.tick(1_000);
        paper.account_mut().on_trade(&print(2));
        assert_eq!(script.borrow().submits, 0, "{mode:?}");
    }
}

/// What the broker has not said is told as unknown, never as flat or as a day
/// with nothing on it.
#[test]
fn what_a_broker_has_not_said_is_told_as_unknown() {
    let cases = [
        (TradeMode::Demo, false, [true, true, true]),
        (TradeMode::Real, true, [false, false, false]),
        // The venue reads, but whose day it is is not known.
        (TradeMode::Unknown, false, [true, true, false]),
    ];
    for (mode, unread, known) in cases {
        let mut desk = Desk::new();
        desk.count("A", json!(["refuse", "no"]));
        let mut paper = desk.chart(SessionSource::Live);
        let (venue, script) = broker(mode);
        script.borrow_mut().unread = unread;
        paper.account_mut().attach_broker(venue);
        buy(&mut paper, 1);
        let decided = desk.locks.counting().take_decided();
        let ask = &decided.last().expect("asked").ask;
        let told = [ask.position.is_ok(), ask.orders.is_ok(), ask.day.is_ok()];
        assert_eq!(told, known, "{mode:?} unread {unread}");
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
    desk.locks
        .watch("A", &source, None, None, false)
        .expect("a lock");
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
fn a_refused_press_answers_why_and_is_said_on_the_strip_or_from_a_hidden_chart_as_the_toast() {
    let mut desk = Desk::new();
    desk.count("Far", json!(["refuse", "too far"]));
    for shown in [true, false] {
        let mut paper = desk.chart(SessionSource::Live);
        paper.settle_lock_words(Instant::now(), desk.now_ms, shown.then_some(0));
        let _ = paper.take_toast();
        let answer = paper.execute(TradeCommand::Market { side: Side::Buy });
        let Some(TradeRefusal::Locked(why)) = answer.refusal else {
            panic!("{answer:?}");
        };
        assert_eq!(why.sentence, "Far: too far");
        paper.settle_lock_words(Instant::now(), desk.now_ms, shown.then_some(0));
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
    paper.settle_lock_words(from + Duration::from_secs(after), 0, Some(0));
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
fn a_yes_holds_the_account_it_was_asked_on_and_no_other() {
    for asked_at_broker in [false, true] {
        let mut desk = Desk::new();
        desk.count("A", asking("refuse", "pause"));
        let mut paper = desk.chart(SessionSource::Live);
        let (venue, _script) = broker(TradeMode::Demo);
        let mut venue = Some(venue);
        if asked_at_broker {
            paper
                .account_mut()
                .attach_broker(venue.take().expect("one"));
        }
        assert!(!buy_one(&mut paper));
        assert!(settled(&mut paper, Instant::now(), 0).is_some());
        // Asked on the simulator, the chart goes to the broker before the yes.
        if let Some(venue) = venue {
            paper.account_mut().attach_broker(venue);
        }
        let answered = paper.answer_lock_question("pause", Reply::Yes);
        assert_eq!(answered.is_ok(), asked_at_broker);
        let paused = matches!(paper.account().lock_standing(), Answer::Refuse(_));
        assert_eq!(paused, asked_at_broker);
        let sim = desk.chart(SessionSource::Live);
        assert_eq!(sim.account().lock_standing(), Answer::Pass);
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
