//! The list over a real account, trading lock and script list, on an engine
//! double whose lock text is the JSON of its title, its inputs and its answer.

use std::cell::Cell;
use std::time::Instant;

use quantick_chart::state::ChartState;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_engine::{Side, Trade};
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use quantick_paper::trading_lock::store::HostedLock;
use quantick_paper::trading_lock::{ClockTime, LockHandle, TradingLock};
use quantick_session::lock_watch::inputs::InputChange;
use quantick_session::lock_watch::{LockAsks, LockWatch};
use quantick_stores::watched_locks::FILE;
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::*;
use crate::scratch::ScratchDir;
use quantick_indicators::InputValue;

/// 2026-12-28 at noon, UTC.
const NOON: i64 = 1_798_459_200_000;
const SOURCES: [SessionSource; 2] = [SessionSource::Live, SessionSource::Replay];

thread_local! {
    /// The engine loads no text that holds this.
    static DOWN: Cell<Option<&'static str>> = const { Cell::new(None) };
}

struct Engine;
struct Lock(Value);

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let text = source.lines().find(|line| line.starts_with('{'));
        let text = text.filter(|text| DOWN.get().is_none_or(|down| !text.contains(down)));
        let lock = text.and_then(|text| serde_json::from_str(text).ok());
        Ok(Box::new(Lock(lock.ok_or(ScriptFault::OutOfMemory)?)))
    }
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
}

impl Script for Lock {
    fn call(&mut self, hook: &str, _: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook != "__quantickAsk" {
            return Ok(json!({
                "declared": {
                    "kind": "lock", "title": self.0["title"], "bars": [], "standing": false,
                },
                "inputs": self.0["inputs"],
            }));
        }
        match self.0["says"].as_str() {
            Some("late") => Err(ScriptFault::Late),
            Some("slow") => Err(ScriptFault::OutOfTime { measured: None }),
            _ => Ok(self.0["says"].clone()),
        }
    }
}

/// A lock titled `title` with whole-number `inputs`, each looser as it grows,
/// that answers `says`.
fn text(title: &str, inputs: &[(&str, &str)], says: Value) -> String {
    let inputs: Vec<_> = (inputs.iter())
        .map(|(key, title)| {
            json!({
                "type": "int", "key": key, "title": title, "default": "3", "unit": "pts",
                "looser": "up",
            })
        })
        .collect();
    json!({ "title": title, "inputs": inputs, "says": says }).to_string()
}

struct Desk {
    dir: ScratchDir,
    locks: WatchedLocks,
    host: LockHandle,
}

fn list(dir: &ScratchDir) -> WatchedLocks {
    let mut locks = WatchedLocks::new(LockWatch::new(&Engine, Instant::now), &Engine);
    locks.open(&dir.join(FILE));
    locks
}

impl Desk {
    fn new() -> Self {
        let dir = ScratchDir::new("lock-list");
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        rules.pause.enabled = true;
        rules.daily_loss.enabled = true;
        rules.daily_loss.limit_points = 100.into();
        rules.daily_loss.contract_margin_points = 10.into();
        rules.daily_loss.final_contract_points = 10.into();
        Self {
            locks: list(&dir),
            host: LockHandle::new(TradingLock::new(rules, None)),
            dir,
        }
    }

    fn tick(&mut self) {
        let zone = TzOffset::default();
        let date = CivilDate::from_ms(NOON, zone);
        (self.host).tell(NOON, date, ClockTime::from_ms(NOON, zone));
        self.locks.counting().follow_live(&self.host, NOON, zone);
        self.locks.tick(NOON);
    }

    fn chart(&mut self, source: SessionSource) -> TabPaper<PaperAccount> {
        self.tick();
        let mut account = PaperAccount::with_trades_dir(self.dir.join("trades"));
        account.set_symbol("LOCKX");
        account.set_session_source(source);
        account.set_trading_lock(self.host.clone());
        account.set_lock_asset("LOCKX");
        let mut paper = TabPaper::new(account);
        paper.count_with(self.locks.counting());
        paper.account_mut().on_trade(&print(0, 1_000));
        paper
    }

    /// Have `script` read `text`, and count.
    fn count(&mut self, script: &str, text: &str) {
        self.locks
            .watch(script, text, None, None, false)
            .expect("a lock");
        self.locks.count(script, true, false).expect("it counts");
    }

    fn read(&mut self, paper: &TabPaper<PaperAccount>) -> LockList {
        self.tick();
        read(paper, &self.locks, |_, _| LockFile::Same)
    }
}

fn print(at: u64, price: i64) -> Trade {
    Trade {
        agg_id: at,
        timestamp_ms: NOON + i64::try_from(at).expect("small") * 1_000,
        price: price.into(),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// Buy one at 1,000 and sell it at `price`; whether the entry went.
fn trade(paper: &mut TabPaper<PaperAccount>, price: i64) -> bool {
    let account = paper.account_mut();
    let sent = account.try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    account.on_trade(&print(1, 1_000));
    account.on_trade(&print(2, price));
    account.close_position();
    account.on_trade(&print(3, price));
    sent.is_ok()
}

fn row<'a>(list: &'a LockList, id: &str) -> &'a ListedLock {
    let mut rows = list.locks.iter();
    rows.find(|row| row.id == id)
        .unwrap_or_else(|| panic!("{id}: {list:?}"))
}

/// Each setting: its name and its value today and next.
fn values(row: &ListedLock) -> Vec<(&str, &str, &str)> {
    fn text<'a>(of: &'a Option<String>, none: &'a str) -> &'a str {
        of.as_deref().unwrap_or(none)
    }
    (row.settings.iter())
        .map(|set| {
            let (today, next) = (text(&set.today, "-"), text(&set.next, "-"));
            (set.name.as_str(), today, next)
        })
        .collect()
}

#[test]
fn the_rules_say_the_day_of_the_chart_quiet_traded_or_locked() {
    for source in SOURCES {
        for (sold, word, says, streak) in [
            (None, Word::Allows, "0 pts lost, 100 left", 0),
            (Some(950), Word::Allows, "50 pts lost, 50 left", 1),
            (Some(880), Word::Refuses, "", 1),
        ] {
            let case = format!("{source:?}, sold at {sold:?}");
            let mut desk = Desk::new();
            let mut paper = desk.chart(source);
            if let Some(price) = sold {
                assert!(trade(&mut paper, price), "{case}");
            }
            let list = desk.read(&paper);
            assert_eq!(list.replay, source == SessionSource::Replay, "{case}");
            assert_eq!(list.standing.is_some(), word == Word::Refuses, "{case}");
            let ids: Vec<_> = list.locks.iter().map(|row| row.id.as_str()).collect();
            let rules = [
                "daily_loss",
                "auto_flatten",
                "max_size",
                "stop",
                "pause",
                "cutoff",
            ];
            assert_eq!(ids, rules, "{case}");

            let loss = row(&list, "daily_loss");
            let said = loss.now.clone().expect("it is on");
            assert_eq!(said.word, word, "{case}: {said:?}");
            if word == Word::Refuses {
                assert_eq!(Some(&said), list.standing.as_ref(), "{case}");
                assert_eq!(row(&list, "pause").now, None, "{case}: another stands");
            } else {
                assert_eq!(said.text, says, "{case}");
                let pause = row(&list, "pause").now.clone().expect("it is on");
                assert_eq!(pause.word, Word::Allows, "{case}");
                assert_eq!(pause.text, format!("{streak} losses in a row"), "{case}");
            }
            let stop = row(&list, "stop");
            assert_eq!((stop.counts_today, &stop.now), (Counts::Off, &None));
            assert!(list.locks.iter().all(|row| row.problem.is_none()), "{case}");
        }
    }
}

#[test]
fn what_stands_says_whether_it_refuses_and_no_other_rule_says_it_allows() {
    type Act = fn(&LockHandle, RouteAsset<'_>);
    let lost = |_: &LockHandle, at: RouteAsset<'_>| assert_eq!(at.asset, "LOCKX");
    let paused = |lock: &LockHandle, at: RouteAsset<'_>| lock.pause_now(at, 5).expect("it pauses");
    let shut = |lock: &LockHandle, at: RouteAsset<'_>| lock.lock_now(at).expect("it locks");
    let killed = |lock: &LockHandle, _: RouteAsset<'_>| lock.trip_day().expect("it trips");
    let cases: [(LockMode, Act, Word, Option<&str>); 5] = [
        (LockMode::Refuse, lost, Word::Refuses, Some("daily_loss")),
        (LockMode::Warn, lost, Word::Warns, Some("daily_loss")),
        (LockMode::Warn, paused, Word::Refuses, Some("pause")),
        (LockMode::Warn, shut, Word::Refuses, None),
        (LockMode::Warn, killed, Word::Refuses, None),
    ];
    for (mode, act, word, says) in cases {
        let mut desk = Desk::new();
        let mut rules = desk.host.report().rules.clone();
        rules.mode = mode;
        desk.host = LockHandle::new(TradingLock::new(rules, None));
        let mut paper = desk.chart(SessionSource::Live);
        let counts = match mode {
            LockMode::Refuse => Counts::EveryAccount,
            LockMode::Warn => Counts::Warns,
        };
        let quiet = desk.read(&paper);
        assert_eq!(quiet.standing, None);
        assert_eq!(row(&quiet, "max_size").counts_today, counts);
        assert_eq!(row(&quiet, "stop").counts_next, Counts::Off);

        assert!(trade(&mut paper, 880));
        act(&desk.host, paper.account().lock_at());
        let list = desk.read(&paper);
        let standing = list.standing.clone().expect("it stands");
        assert_eq!(standing.word, word, "{standing:?}");
        for row in &list.locks {
            let said = (says == Some(row.id.as_str())).then(|| standing.clone());
            assert_eq!(row.now, said, "{}: {standing:?}", row.id);
        }
    }
}

#[test]
fn a_rule_edited_on_a_traded_day_names_both_values_and_an_assets_own_names_the_asset() {
    let mut desk = Desk::new();
    let mut paper = desk.chart(SessionSource::Live);
    assert!(trade(&mut paper, 990));
    let mut wanted = desk.host.report().rules.clone();
    wanted.max_size.contracts = 5.into();
    wanted.cutoff.enabled = true;
    desk.host.set_rules(wanted.clone()).expect("it takes them");
    let list = desk.read(&paper);
    let size = row(&list, "max_size");
    assert_eq!(values(size), [("max_size.contracts", "2", "5")]);
    assert_eq!((size.name.as_str(), &size.asset), ("max size", &None));
    assert_eq!(size.settings[0].unit.as_deref(), Some("contracts"));
    let cutoff = row(&list, "cutoff");
    assert_eq!(
        (cutoff.counts_today, cutoff.counts_next, &cutoff.now),
        (Counts::Off, Counts::EveryAccount, &None)
    );
    let names: Vec<_> = values(cutoff).iter().map(|value| value.0).collect();
    let flags = ["cutoff.when_day_negative", "cutoff.when_last_trade_lost"];
    assert_eq!(names, ["cutoff.at", flags[0], flags[1]]);

    let own = wanted.clone();
    wanted.assets.insert("LOCKX".to_owned(), own);
    desk.host.set_rules(wanted).expect("it takes them");
    let list = desk.read(&paper);
    let assets = list.locks.iter().map(|row| row.asset.as_deref());
    assert!(assets.eq([Some("LOCKX"); 6]));
}

#[test]
fn every_script_is_listed_with_what_counts_today_and_what_waits() {
    for source in SOURCES {
        let mut desk = Desk::new();
        let nothing = || json!(["nothing"]);
        let most = ("most", "Most points");
        desk.count("a.js", &text("A", &[most], json!(["warn", "careful"])));
        desk.count("b.js", &text("B", &[most, ("few", "Few")], nothing()));
        desk.count("c.js", &text("C", &[], nothing()));
        let watched = text("D", &[], nothing());
        desk.locks
            .watch("d.js", &watched, None, None, false)
            .expect("a lock");
        let mut live = desk.chart(SessionSource::Live);
        assert!(trade(&mut live, 1_010));
        let mut paper = desk.chart(source);
        assert!(trade(&mut paper, 1_010), "{source:?}");
        let change = InputChange {
            name: "most".to_owned(),
            value: Some(InputValue::Int(9)),
        };
        desk.locks.set_inputs("a.js", &[change], false).expect("it");
        // Another title and one input for another.
        let edited = text("B2", &[most, ("new", "New")], nothing());
        desk.locks
            .watch("b.js", &edited, None, None, false)
            .expect("a lock");
        desk.locks.stop("c.js", false).expect("it stops");

        let list = desk.read(&paper);
        let a = row(&list, "a.js");
        assert_eq!(values(a), [("most", "3", "9")], "{source:?}");
        assert_eq!((a.name.as_str(), a.text_waits), ("A", false));
        assert_eq!(a.counts_today, Counts::EveryAccount);
        let last = a.last.clone().expect("it was asked");
        assert_eq!((last.word, last.text.as_str()), (Word::Warns, "careful"));
        assert_eq!(last.at_ms, Some(NOON));
        assert_eq!((&a.now, &a.asset), (&None, &None), "it says nothing before");

        let b = row(&list, "b.js");
        assert_eq!((b.name.as_str(), b.text_waits), ("B", true), "{source:?}");
        assert_eq!(
            values(b),
            [("most", "3", "3"), ("few", "3", "-"), ("new", "-", "3")]
        );
        for (id, today, next) in [
            ("c.js", Counts::EveryAccount, Counts::Off),
            ("d.js", Counts::Watches, Counts::Watches),
        ] {
            let row = row(&list, id);
            assert_eq!((row.counts_today, row.counts_next), (today, next), "{id}");
            assert!(row.settings.is_empty() && !row.text_waits, "{id}");
        }
        assert_eq!(list.locks.len(), 6 + 4, "{source:?}");
    }
}

#[test]
fn a_script_that_is_late_gone_or_does_not_load_says_so() {
    let mut desk = Desk::new();
    desk.count("late.js", &text("Late", &[], json!("late")));
    let mut paper = desk.chart(SessionSource::Live);
    assert!(!trade(&mut paper, 1_010), "a late answer refuses");
    let list = desk.read(&paper);
    let late = row(&list, "late.js");
    let last = late.last.clone().expect("it was asked");
    assert_eq!(last.word, Word::NoAnswer);
    assert!(!last.text.is_empty());

    for file in [LockFile::Missing, LockFile::Unreadable, LockFile::Edited] {
        let list = read(&paper, &desk.locks, |_, _| file);
        assert_eq!(row(&list, "late.js").file, Some(file));
        assert_eq!(row(&list, "max_size").file, None);
    }

    DOWN.set(Some(""));
    desk.locks = self::list(&desk.dir);
    let paper = desk.chart(SessionSource::Live);
    let list = desk.read(&paper);
    let dark = row(&list, "late.js");
    assert_eq!((dark.name.as_str(), &dark.last), ("late.js", &None));
    assert_eq!(
        dark.counts_today,
        Counts::EveryAccount,
        "it refuses entries"
    );
    let why = dark.problem.as_deref().unwrap_or_default();
    assert!(why.starts_with("it does not load: "), "{why}");
    DOWN.set(None);
}

#[test]
fn rules_whose_file_does_not_read_say_so_and_not_that_all_is_well() {
    let mut desk = Desk::new();
    let rules = desk.dir.join("trading-lock.toml");
    std::fs::write(&rules, "[max_size]\nenabled = \"yes\"\n").expect("writes");
    desk.host = HostedLock::open(rules, desk.dir.join("day.toml"))
        .handle
        .clone();
    let paper = desk.chart(SessionSource::Live);
    let list = desk.read(&paper);
    assert_eq!(list.locks.len(), 6);
    for row in &list.locks {
        let why = row.problem.as_deref().unwrap_or_default();
        assert!(
            why.contains("rules file cannot be read"),
            "{}: {why}",
            row.id
        );
        assert_eq!(row.now, None, "{}", row.id);
    }
}

#[test]
fn a_waiting_text_that_does_not_load_says_so_beside_todays_that_does() {
    let mut desk = Desk::new();
    desk.count("a.js", &text("Old", &[], json!(["nothing"])));
    let mut paper = desk.chart(SessionSource::Live);
    assert!(trade(&mut paper, 1_010));
    let edited = text("New", &[], json!(["nothing"]));
    desk.locks
        .watch("a.js", &edited, None, None, false)
        .expect("a lock");
    DOWN.set(Some("New"));
    desk.locks = self::list(&desk.dir);
    let paper = desk.chart(SessionSource::Live);
    let list = desk.read(&paper);
    let a = row(&list, "a.js");
    assert_eq!((a.name.as_str(), a.text_waits), ("Old", true));
    let why = a.problem.as_deref().unwrap_or_default();
    assert!(
        why.starts_with("from the next session date it does not load: "),
        "{why}"
    );
    DOWN.set(None);
}

#[test]
fn a_script_too_slow_while_watched_says_so_only_while_no_order_asks_it() {
    let mut desk = Desk::new();
    let slow = text("Slow", &[], json!("slow"));
    desk.locks
        .watch("slow.js", &slow, None, None, false)
        .expect("a lock");
    let mut paper = desk.chart(SessionSource::Live);
    paper.account_mut().record_lock_questions(true);
    for _ in 0..3 {
        assert!(trade(&mut paper, 1_010));
    }
    let mut asks = LockAsks::default();
    asks.take(paper.account_mut(), &ChartState::new(TICK.of(50)), false);
    desk.locks.watch.hear(&mut asks);
    desk.tick();
    desk.tick();
    let list = desk.read(&paper);
    let why = row(&list, "slow.js").problem.as_deref().unwrap_or_default();
    assert!(why.contains("watch it again"), "{why}");

    desk.locks.count("slow.js", true, false).expect("it counts");
    let list = desk.read(&paper);
    let slow = row(&list, "slow.js");
    assert_eq!(
        (slow.counts_next, &slow.problem),
        (Counts::EveryAccount, &None)
    );
}
