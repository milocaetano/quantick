//! A throwaway probe of lock scripts that hold the entry buttons. Every test here
//! ends by failing on purpose, so the run's log shows what it saw.

use std::sync::PoisonError;
use std::sync::atomic::{AtomicU32, Ordering};

use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::trade::{
    ChartPick, DeskReport, Paper, PaperOwner, PickRefusal, TradeDesk,
};
use quantick_engine::civil::TzOffset;
use quantick_engine::{Side, Trade};
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use quantick_paper::PaperAccount;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_paper::format::PositionSummary;
use quantick_paper::report::SessionSource;
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_paper::risk_sizing::RiskState;
use quantick_paper::trading_lock::{ClockTime, CutoffRule, LockMarks, LockMode, LockRules};
use quantick_session::lock_watch::counting::StandingAnswer;
use quantick_session::paper::{SharedChange, TabPaper, TradeCommand, TradeOutcome};
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::watched_locks::FILE;
use quantick_trading::{Order, OrderIntent, TradeOrigin};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::lock_calls_tests::Host;
use super::lock_count_tests::{STUCK_ALONE, healthy, patient};
use super::*;

const MINUTE: i64 = 60_000;
const MIDNIGHT: i64 = 1_798_416_000_000;
const PRICE: i64 = 100_000;

// Three locks written from the reference alone.

const DAY_LOSS: &str = r#"lock("Day loss limit", { standing: true }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  if (ask.day.unknown) return { refuse: `the day is not known: ${ask.day.unknown}` };
  const result = Number(ask.day.result);
  if (result <= -most) return { refuse: `the day is at ${result} points, the limit is -${most}` };
  if (result <= -most / 2) return { warn: `half of the day's limit is gone: ${result} points` };
});
const most = input.float("Most points lost", 100, { min: 1 });
"#;

const STREAK: &str = r#"lock("Losses in a row", { standing: true }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  if (ask.day.unknown) return { refuse: `the day is not known: ${ask.day.unknown}` };
  if (ask.day.losingStreak >= most) return { refuse: `${ask.day.losingStreak} losses in a row` };
});
const most = input.int("Most losses in a row", 2, { min: 1 });
"#;

const CANDLE: &str = r#"lock("Big candle", { bars: { "1m": 2 }, standing: true }, (ask) => {
  if (ask.kind === "position_stop" || ask.kind === "order_stop") return;
  const bars = ask.bars["1m"];
  if (bars.unknown) return;
  const last = bars.find((bar) => !bar.forming);
  if (!last) return;
  const range = last.high - last.low;
  if (range > most) return { refuse: `the last 1m candle is ${range} points tall` };
});
const most = input.float("Tallest candle", 200, { min: 1 });
"#;

const LUNCH: &str = r#"lock("Lunch", { standing: true }, (ask) => {
  if (ask.clock.unknown) return { refuse: `the time is not known: ${ask.clock.unknown}` };
  if (ask.clock >= from && ask.clock < to) return { refuse: `no entries from ${from} to ${to}` };
});
const from = input.string("From", "12:00");
const to = input.string("To", "13:00");
"#;

/// Holds the buttons and lets every order go: the hint and the gate told apart.
const HINT_ONLY: &str = r#"lock("Hint only", { standing: true }, (ask) => {
  if (ask.kind === "standing") return { refuse: "shut" };
});"#;

fn standing_only(title: &str, body: &str) -> String {
    format!(
        "lock(\"{title}\", {{ standing: true }}, (ask) => {{\n  if (ask.kind !== \"standing\") return;\n  {body}\n}});"
    )
}

/// The real engine for the hints, counting how often a script is asked.
struct Tally {
    inner: &'static dyn ScriptRuntime,
    asked: AtomicU32,
}

struct Told {
    script: Box<dyn Script>,
    tally: &'static Tally,
}

/// `Tally` as the port sees it, so a script can keep the tally.
struct Counted(&'static Tally);

impl Counted {
    fn told(&self, script: Box<dyn Script>) -> Box<dyn Script> {
        Box::new(Told {
            script,
            tally: self.0,
        })
    }
}

impl ScriptRuntime for Counted {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        Ok(self.told(self.0.inner.load(source, limits)?))
    }
    fn load_ahead(
        &self,
        source: &str,
        limits: ScriptLimits,
    ) -> Result<Box<dyn Script>, ScriptFault> {
        Ok(self.told(self.0.inner.load_ahead(source, limits)?))
    }
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        self.0.inner.detach(job);
    }
}

impl Script for Told {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
        if input["ask"].is_object() {
            self.tally.asked.fetch_add(1, Ordering::SeqCst);
        }
        self.script.call(hook, input, fuel)
    }
}

/// The active tab as `trade.lock.read` reaches it.
struct ReadDesk<'a>(&'a mut TestTab);

impl ReadDesk<'_> {
    fn paper(&self) -> &TabPaper<PaperAccount> {
        &self.0.paper
    }
    fn paper_mut(&mut self) -> &mut TabPaper<PaperAccount> {
        &mut self.0.paper
    }
}

impl DeskReport for ReadDesk<'_> {
    fn show_report(&mut self, _: quantick_paper::report::scope::PreparedReport) {}
    fn reset_report(&mut self) {}
    fn report_change(
        &mut self,
        _: Option<quantick_paper::report::snapshot::ReportChange>,
        _: TzOffset,
    ) -> quantick_paper::report::snapshot::ReportReadout {
        unreachable!("no report is read here")
    }
    fn selected_trade_index(&self) -> Option<usize> {
        None
    }
    fn ledger_view(&mut self, _: &LedgerViewChange) -> (LedgerView, bool) {
        unreachable!("no ledger is read here")
    }
}

impl TradeDesk for ReadDesk<'_> {
    fn account(&self) -> &PaperAccount {
        self.paper().account()
    }
    fn account_mut(&mut self) -> &mut PaperAccount {
        self.paper_mut().account_mut()
    }
    fn ruler_ticks(&self) -> u32 {
        self.paper().ruler_ticks()
    }
    fn set_ruler_ticks(&mut self, ticks: u32) {
        let _ = self.paper_mut().set_ruler_ticks(ticks);
    }
    fn execute_as(&mut self, command: TradeCommand, origin: TradeOrigin) -> TradeOutcome {
        self.paper_mut().execute_as(command, origin)
    }
    fn working_orders(&self) -> &[Order] {
        self.paper().working_orders()
    }
    fn risk_report(&self) -> (RiskState, bool) {
        self.paper().risk_report()
    }
    fn position_summary(&self) -> Option<PositionSummary> {
        self.paper().position_summary()
    }
    fn scripts_standing(&self) -> Vec<(String, Option<StandingAnswer>)> {
        self.paper().scripts_standing()
    }
    fn lock_marks(&self) -> Option<LockMarks> {
        self.paper().lock_marks()
    }
}

struct ReadOwner<'a>(ReadDesk<'a>);

impl PaperOwner for ReadOwner<'_> {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        Some(&self.0)
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        Some(&mut self.0)
    }
    fn persist(&mut self, _: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        unreachable!("no journal is read here")
    }
    fn journal_timezone(&self) -> TzOffset {
        TzOffset::default()
    }
    fn edit_journal(&mut self, _: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        unreachable!("no journal is edited here")
    }
    fn pick_ledger_trade(&mut self, _: Option<ChartPick<'_>>) -> Result<bool, PickRefusal> {
        Err(PickRefusal::NoLedger)
    }
}

impl Lend<Paper> for Host {
    fn lend(&mut self) -> Box<dyn PaperOwner + '_> {
        let owner = ReadOwner(ReadDesk(self.desk.runtime.active_tab_mut()));
        Box::new(owner) as Box<dyn PaperOwner + '_>
    }
}

/// What the entry buttons show.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Buttons {
    blocked: Option<String>,
    padlock: bool,
    hover: String,
    reverse: Option<String>,
    exits: bool,
}

struct Probe {
    name: &'static str,
    host: Host,
    home: ScratchDir,
    tally: &'static Tally,
    now_ms: i64,
    price: i64,
    prints: u64,
    printed_ms: i64,
    seen: Vec<String>,
    wrong: Vec<String>,
}

impl Probe {
    fn new(name: &'static str) -> Self {
        Self::timed(name, patient)
    }

    fn timed(name: &'static str, clock: fn() -> Instant) -> Self {
        let home = ScratchDir::new("buttons-probe");
        let mut host = Host::open(&home);
        host.desk.runtime.tz = TzOffset::new(-180);
        let tally: &'static Tally = Box::leak(Box::new(Tally {
            inner: crate::scripts::lock_hint_runtime(),
            asked: AtomicU32::new(0),
        }));
        let mut probe = Self {
            name,
            host,
            home,
            tally,
            now_ms: 0,
            price: PRICE,
            prints: 0,
            printed_ms: 0,
            seen: Vec::new(),
            wrong: Vec::new(),
        };
        probe.count_the_asks(clock);
        probe.at(0, 9, 0);
        probe
    }

    /// The locks open again over their file, the hints' engine counted and the
    /// orders' answers timed by `clock`.
    fn count_the_asks(&mut self, clock: fn() -> Instant) {
        let hints: &'static Counted = Box::leak(Box::new(Counted(self.tally)));
        let orders = crate::scripts::lock_script_runtime();
        let mut locks = WatchedLocks::new(LockWatch::new(orders, clock), hints);
        locks.open(&self.home.join(FILE));
        self.host.desk.runtime.watched_locks = locks;
    }

    fn see(&mut self, what: impl Into<String>) {
        self.seen.push(what.into());
    }

    fn check(&mut self, holds: bool, what: impl Into<String>) {
        let what = what.into();
        if holds {
            self.seen.push(format!("ok: {what}"));
        } else {
            self.seen.push(format!("WRONG: {what}"));
            self.wrong.push(what);
        }
    }

    /// Always fails: the log is the report.
    fn join(&mut self, other: Self) {
        self.seen.extend(other.seen);
        self.wrong.extend(other.wrong);
    }

    fn finish(self) {
        let mut told = format!("PROBE {}: {} wrong\n", self.name, self.wrong.len());
        for line in &self.seen {
            told += &format!("PROBE {} | {}\n", self.name, line.replace('\n', " / "));
        }
        panic!("{told}");
    }

    fn call(&mut self, id: &str, input: Value) -> Value {
        match self.host.invoke(id, &input) {
            Ok(answer) => answer,
            Err(refused) => {
                self.check(false, format!("{id} {input} was refused: {refused:?}"));
                Value::Null
            }
        }
    }

    /// Write, watch and count `source`, without the check `script.save` makes.
    fn add(&mut self, file: &str, source: &str) {
        self.home.write(format!("library/{file}"), source);
        self.call("trade.lock.script.watch", json!({ "script": file }));
        self.counts(file, true);
    }

    fn counts(&mut self, file: &str, counts: bool) -> Value {
        self.call(
            "trade.lock.script.count",
            json!({ "script": file, "counts": counts }),
        )
    }

    /// `trade.lock.read`'s list of scripts.
    fn read(&mut self) -> Value {
        self.call("trade.lock.read", json!({}))["scripts"].clone()
    }

    /// What `trade.lock.script.answers` says stands, lock by lock.
    fn sentences(&mut self) -> String {
        let read = self.call("trade.lock.script.answers", json!({}));
        let locks = read["locks"].as_array().cloned().unwrap_or_default();
        let told = locks
            .iter()
            .map(|lock| format!("{}={}", lock["script"], lock["standing"]));
        told.collect::<Vec<_>>().join("; ")
    }

    fn asked(&self) -> u32 {
        self.tally.asked.load(Ordering::SeqCst)
    }

    fn account(&mut self) -> &mut PaperAccount {
        let paper: &mut TabPaper<PaperAccount> = &mut self.host.desk.runtime.active_tab_mut().paper;
        paper.account_mut()
    }

    fn buttons(&self) -> Buttons {
        let paper = &self.host.desk.runtime.active_tab().paper;
        let bar = paper.trade_bar("");
        let actions = paper.position_actions();
        Buttons {
            blocked: bar.blocked,
            padlock: bar.rule_locked,
            hover: bar.buy.hover,
            reverse: actions.reverse_block,
            exits: actions.exits,
        }
    }

    fn print(&mut self, price: i64) {
        self.price = price;
        self.prints += 1;
        self.printed_ms = self.now_ms.max(self.printed_ms + 1);
        crate::metrics::pin_wall_clock(Some(self.now_ms));
        let print = Trade {
            agg_id: self.prints,
            timestamp_ms: self.printed_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let runtime = &mut self.host.desk.runtime;
        let tab = runtime.active_tab_mut();
        tab.port.events.push_back(FeedEvent::LiveBatch(vec![print]));
        runtime.drain_tabs(&test_config());
    }

    fn at(&mut self, day: i64, hour: i64, minute: i64) {
        self.now_ms = MIDNIGHT + (day * 1_440 + hour * 60 + minute + 180) * MINUTE;
        self.print(self.price);
    }

    /// The time stands still until no lock is being asked.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        crate::metrics::pin_wall_clock(Some(self.now_ms));
        let runtime = &mut self.host.desk.runtime;
        while runtime.watched_locks.counting().looking() {
            assert!(Instant::now() < deadline, "no answer came");
            std::thread::sleep(Duration::from_millis(1));
            runtime.drain_tabs(&test_config());
        }
    }

    /// `ms` pass, with a print each tenth of a second.
    fn pass(&mut self, ms: i64) {
        for _ in 0..ms / 100 {
            self.now_ms += 100;
            self.print(self.price);
            self.settle();
        }
    }

    /// How long until `wanted`, in the app's milliseconds; at most ten seconds.
    fn until(&mut self, what: &str, wanted: impl Fn(&Buttons) -> bool) -> Buttons {
        let from = self.now_ms;
        self.settle();
        while !wanted(&self.buttons()) && self.now_ms - from < 10_000 {
            self.pass(100);
        }
        let (took, now) = (self.now_ms - from, self.buttons());
        let holds = wanted(&now) && took <= 2_000;
        self.check(holds, format!("{what} after {took} ms: {now:?}"));
        now
    }

    /// One order at the market: `sent`, or the refusal, and the time it took.
    fn buy(&mut self) -> (String, Duration) {
        let before = self.answers();
        let account = self.account();
        let _ = account.take_toast();
        let from = Instant::now();
        let sent = account.try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
        let took = from.elapsed();
        let said = account.take_toast().unwrap_or_default();
        let told = match sent {
            Ok(_) => format!("sent ({said})"),
            Err(refused) => format!("refused: {}", refused.sentence()),
        };
        self.print(self.price);
        let asked = self.answers() - before;
        (format!("{told} [asked of {asked}]"), took)
    }

    /// How many answers about orders were kept.
    fn answers(&mut self) -> usize {
        self.host.desk.runtime.watched_locks.watch.after(0).count()
    }

    fn close(&mut self, points: i64) {
        self.now_ms += 1_000;
        self.print(PRICE + points);
        self.account().close_position();
        self.print(PRICE + points);
    }

    fn trade(&mut self, points: i64) {
        self.print(PRICE);
        let (told, _) = self.buy();
        self.check(told.starts_with("sent"), format!("the day's trade: {told}"));
        self.close(points);
    }
}

#[test]
#[ignore = "run once already"]
fn a_authors_three_locks() {
    let _healthy = healthy();
    let mut p = Probe::new("authors");
    for (file, source) in [
        ("day-loss.js", DAY_LOSS),
        ("streak.js", STREAK),
        ("candle.js", CANDLE),
        ("lunch.js", LUNCH),
        ("hint.js", HINT_ONLY),
    ] {
        let checked = p.call("script.check", json!({ "source": source }));
        p.see(format!(
            "check {file}: ok {} | {} | errors {}",
            checked["ok"], checked["summary"], checked["errors"]
        ));
        let save = json!({ "name": file, "source": source, "role": "lock" });
        let saved = p.call("script.save", save);
        p.see(format!("save {file}: {}", saved["summary"]));
    }
    let api = p.call("script.api@2", json!({ "kind": "lock" }));
    let contract = api["contract"].as_str().unwrap_or_default().to_owned();
    p.check(
        contract.contains("standing: true"),
        "script.api's lock contract says standing: true",
    );
    p.see(format!(
        "api steps {} | kinds {}",
        api["steps"], api["kinds"]
    ));

    p.add("day-loss.js", DAY_LOSS);
    p.until("free at the start", |b| b.blocked.is_none());
    p.pass(1_200);
    let read = p.read();
    p.check(
        read == json!([{ "script": "day-loss.js", "says": "nothing" }]),
        format!("read says {read}"),
    );
    p.trade(-60);
    p.until("half gone is warned", |b| {
        b.hover.contains("half of the day")
    });
    let now = p.buttons();
    p.check(
        now.blocked.is_none() && !now.padlock,
        "a warning holds nothing",
    );
    p.print(PRICE);
    let (told, _) = p.buy();
    p.check(
        told.starts_with("sent"),
        format!("an order under a warning: {told}"),
    );
    p.close(-60);
    p.until("the day's limit holds", |b| {
        b.padlock
            && b.blocked.as_deref().is_some_and(|why| {
                why.contains("Day loss limit") && why.contains("the day is at -120 points")
            })
    });
    let (read, words) = (p.read(), p.sentences());
    p.check(
        read == json!([{ "script": "day-loss.js", "says": "refuse" }]),
        format!("read says {read}"),
    );
    p.check(
        words.contains("refuse: the day is at -120 points"),
        format!("answers says {words}"),
    );
    let (told, _) = p.buy();
    p.check(
        told.contains("Day loss limit: the day is at -120"),
        format!("an order: {told}"),
    );
    // The next day.
    p.at(1, 9, 0);
    p.until("free the next day", |b| b.blocked.is_none() && !b.padlock);
    let (told, _) = p.buy();
    p.check(told.starts_with("sent"), format!("the next day: {told}"));
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn b_streak_candle_and_clock() {
    let _healthy = healthy();
    let mut p = Probe::new("streak");
    p.add("streak.js", STREAK);
    // Three held, closed one by one: two losses, then a gain that frees it.
    p.trade(-10);
    p.print(PRICE);
    let three = OrderIntent::market(Side::Buy, Decimal::from(3));
    let sent = p.account().try_place_intent(three).is_ok();
    p.check(sent, "three are bought after one loss");
    p.print(PRICE);
    p.pass(1_500);
    let free = p.buttons();
    p.check(free.blocked.is_none(), format!("one loss: {free:?}"));
    p.print(PRICE - 10);
    p.account().close_half(Decimal::ONE);
    p.print(PRICE - 10);
    let now = p.until("two losses in a row hold", |b| {
        b.blocked
            .as_deref()
            .is_some_and(|why| why.contains("2 losses in a row"))
    });
    p.check(
        now.exits && now.reverse == now.blocked,
        format!("held: exits stay, Reverse is held too: {now:?}"),
    );
    p.print(PRICE + 50);
    p.account().close_half(Decimal::ONE);
    p.print(PRICE + 50);
    p.until("a gain frees them", |b| b.blocked.is_none());
    p.account().close_position();
    p.print(PRICE + 50);

    let mut c = Probe::new("candle");
    c.add("candle.js", CANDLE);
    c.pass(1_200);
    for (minute, price) in [(1, PRICE), (2, PRICE + 50)] {
        c.at(0, 9, minute);
        c.print(price);
    }
    c.print(PRICE + 400);
    c.pass(1_200);
    let forming = c.buttons();
    c.see(format!("while the tall candle forms: {forming:?}"));
    c.at(0, 9, 3);
    c.until("the tall candle closed", |b| {
        b.blocked
            .as_deref()
            .is_some_and(|why| why.contains("Big candle") && why.contains("points tall"))
    });
    let (told, _) = c.buy();
    c.check(told.contains("points tall"), format!("an order: {told}"));
    // Set through the named call before any trade: at once, no old answer left.
    let tall = json!({ "script": "candle.js", "values": {
        "Tallest candle": { "type": "float", "value": "5000" },
    }});
    c.call("trade.lock.script.inputs.set", tall);
    let now = c.buttons();
    c.check(
        now.blocked.is_none(),
        format!("inputs changed, same frame: {now:?}"),
    );
    c.pass(2_000);
    let (now, read) = (c.buttons(), c.read());
    c.check(
        now.blocked.is_none() && read == json!([{ "script": "candle.js", "says": "nothing" }]),
        format!("inputs changed, two seconds on: {now:?} {read}"),
    );
    let small = json!({ "script": "candle.js", "values": {
        "Tallest candle": { "type": "float", "value": "200" },
    }});
    c.call("trade.lock.script.inputs.set", small);
    c.until("the limit is back", |b| b.blocked.is_some());
    c.at(0, 9, 4);
    c.until("a small candle closed", |b| b.blocked.is_none());
    p.seen.extend(c.seen);
    p.wrong.extend(c.wrong);

    let mut l = Probe::new("lunch");
    l.add("lunch.js", LUNCH);
    l.at(0, 11, 59);
    l.pass(3_000);
    let now = l.buttons();
    l.check(now.blocked.is_none(), format!("11:59: {now:?}"));
    l.at(0, 12, 0);
    l.until("12:00 holds", |b| {
        b.blocked
            .as_deref()
            .is_some_and(|why| why.contains("no entries from 12:00 to 13:00"))
    });
    l.at(0, 13, 0);
    l.until("13:00 frees", |b| b.blocked.is_none());
    p.seen.extend(l.seen);
    p.wrong.extend(l.wrong);
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn c_only_a_hint() {
    let _healthy = healthy();
    let mut p = Probe::new("hint");
    let faults = [
        (
            "trim",
            standing_only("Trims", "return { trim: 1, reason: \"less\" };"),
        ),
        (
            "throw",
            standing_only("Throws", "throw new Error(\"boom\");"),
        ),
        ("loop", standing_only("Loops", "for (;;) {}")),
        ("shape", standing_only("Shape", "return { block: true };")),
        ("silent", standing_only("Silent", "")),
    ];
    // Each beside nothing, then beside a lock that stands.
    for (name, source) in &faults {
        for beside in [false, true] {
            let mut one = Probe::new("hint");
            one.add("one.js", source);
            if beside {
                one.add("hint.js", HINT_ONLY);
            }
            one.pass(6_000);
            let (now, read, words) = (one.buttons(), one.read(), one.sentences());
            let asked = one.asked();
            let blocked = now.blocked.clone().unwrap_or_default();
            let right = if beside {
                blocked.contains("Hint only: shut") && now.padlock
            } else {
                blocked.is_empty() && !now.padlock
            };
            one.check(
                right,
                format!("{name}, beside a lock that stands {beside}: {now:?} read {read} words {words}, asked {asked} times in 6 s"),
            );
            let (told, took) = one.buy();
            one.check(
                told.starts_with("sent"),
                format!("{name}, beside {beside}: an order {told} in {took:?}"),
            );
            p.seen.extend(one.seen);
            p.wrong.extend(one.wrong);
        }
    }
    // Without the flag it is never asked, though it would refuse.
    let mut quiet = Probe::new("no flag");
    quiet.add(
        "quiet.js",
        "lock(\"No flag\", {}, (ask) => { if (ask.kind !== \"entry\") return { refuse: \"asked\" }; });",
    );
    quiet.pass(5_000);
    let (now, read, asked) = (quiet.buttons(), quiet.read(), quiet.asked());
    quiet.check(
        now.blocked.is_none() && asked == 0 && read == Value::Null,
        format!("no flag: {now:?} read {read}, asked {asked} times"),
    );
    let (told, _) = quiet.buy();
    quiet.check(
        told.contains("asked of 1"),
        format!("no flag, an order: {told}"),
    );
    p.seen.extend(quiet.seen);
    p.wrong.extend(quiet.wrong);
    // One that warns, and one that stands but lets orders go, again and again.
    let mut warned = Probe::new("warn");
    let warns = "lock(\"Warns\", { standing: true }, () => ({ warn: \"careful\" }));";
    warned.add("warn.js", warns);
    warned.until("a warning is said", |b| b.hover.contains("careful"));
    let now = warned.buttons();
    let read = warned.read();
    warned.check(
        now.blocked.is_none() && !now.padlock && now.reverse.is_none(),
        format!("a warning holds nothing: {now:?} {read}"),
    );
    warned.add("hint.js", HINT_ONLY);
    warned.until("the strictest is shown", |b| b.blocked.is_some());
    for _ in 0..3 {
        let (told, took) = warned.buy();
        warned.check(
            told.starts_with("sent") && told.contains("asked of 2"),
            format!("pressed while held: {told} in {took:?}"),
        );
    }
    p.seen.extend(warned.seen);
    p.wrong.extend(warned.wrong);
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn d_stuck_beside_others() {
    let _alone = (STUCK_ALONE.write()).unwrap_or_else(PoisonError::into_inner);
    let mut p = Probe::new("stuck");
    // Timed as in the app from here on.
    p.count_the_asks(Instant::now);
    let stuck = standing_only(
        "Stuck",
        "const big = Array(1 << 16).fill(\"ab\"); for (;;) big.join(\",\");",
    );
    p.add("stuck.js", &stuck);
    p.add("hint.js", HINT_ONLY);
    let ten = Instant::now();
    p.pass(8_000);
    p.see(format!("eight seconds of prints took {:?}", ten.elapsed()));
    let (now, read, words, asked) = (p.buttons(), p.read(), p.sentences(), p.asked());
    p.check(
        now.blocked
            .as_deref()
            .is_some_and(|why| why.contains("Hint only")),
        format!("the healthy one beside a stuck one: {now:?} {read} {words}, asked {asked} times"),
    );
    let mut sent = 0;
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        p.pass(1_000);
        let (told, took) = p.buy();
        sent += u32::from(told.starts_with("sent"));
        p.see(format!("an order: {told} in {took:?}"));
    }
    p.check(sent >= 8, format!("{sent} of 10 orders answered in time"));
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn e_an_orders_fields() {
    let _healthy = healthy();
    let mut p = Probe::new("fields");
    let lock = |title: &str, body: &str| {
        format!("lock(\"{title}\", {{ standing: true }}, (ask) => {{ {body} }});")
    };
    let scripts = [
        ("side", lock("Side", "if (ask.side === \"buy\") return { refuse: \"no buys\" };")),
        ("price", lock("Price", "if (ask.price.unknown) return; if (ask.price > 5) return { refuse: \"dear\" };")),
        ("quantity", lock("Size", "if (ask.quantity > 2) return { refuse: \"big\" };")),
        ("stops", lock("Stop", "if (!ask.stops.length) return { refuse: \"no stop\" };")),
        (
            "destructured",
            "lock(\"Taken apart\", { standing: true }, ({ kind, side, day }) => { if (kind === \"standing\") return { refuse: \"x\" }; });".to_owned(),
        ),
        ("spread", lock("Spread", "const mine = { ...ask }; if (mine.kind === \"standing\") return { refuse: \"x\" };")),
        ("in a try", lock("Try", "try { if (ask.side === \"buy\") return; } catch { return; }")),
        ("late guard", lock("Guard", "if (ask.day.unknown) return; if (Number(ask.day.result) < 0) return { refuse: \"down\" }; return ask.side === \"buy\" ? { refuse: \"no buys\" } : undefined;")),
        ("only entries", lock("Entries", "if (ask.kind !== \"entry\") return; return { refuse: \"x\" };")),
        ("no return", "lock(\"Bare\", { standing: true }, (ask) => { refuse: \"no\" });".to_owned()),
        ("the reference's first", "lock(\"Stop too far\", { bars: { \"1m\": 5 }, standing: true }, (ask) => {\n  const bars = ask.bars[\"1m\"];\n  if (bars.unknown) return { refuse: \"the last bars are not known: \" + bars.unknown };\n  if (ask.price.unknown) return { refuse: \"the price is not known: \" + ask.price.unknown };\n  const low = Math.min(...bars.map((bar) => Number(bar.low)));\n  if (ask.side === \"buy\" && ask.price - low > most) return { refuse: \"the low is too far\" };\n});\nconst most = input.float(\"Most points\", 250);".to_owned()),
        ("a word for the flag", "lock(\"Word\", { standing: \"yes\" }, () => {});".to_owned()),
        ("a misspelt flag", "lock(\"Misspelt\", { standin: true }, () => {});".to_owned()),
    ];
    for (name, source) in &scripts {
        let checked = p.call("script.check", json!({ "source": source }));
        p.see(format!(
            "check {name}: ok {} | {} | errors {} | answers {}",
            checked["ok"], checked["summary"], checked["errors"], checked["answers"]
        ));
        let save = json!({ "name": "x.js", "source": source, "role": "lock", "replace": true });
        let saved = p.host.invoke("script.save", &save);
        let saved = saved.map(|saved| saved["summary"].to_string());
        p.see(format!("save {name}: {saved:?}"));
    }
    for (name, source) in &scripts[..4] {
        let mut one = Probe::new("fields");
        one.add("x.js", source);
        one.pass(4_000);
        let (now, read, words, asked) = (one.buttons(), one.read(), one.sentences(), one.asked());
        one.check(
            now.blocked.is_none()
                && read[0]["says"] == "fault"
                && words.contains("there is no order yet")
                && asked == 1,
            format!("live, {name}: {now:?} {read} {words}, asked {asked} times"),
        );
        p.seen.extend(one.seen);
        p.wrong.extend(one.wrong);
    }
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn f_how_often() {
    let _healthy = healthy();
    let mut p = Probe::new("often");
    p.add("day-loss.js", DAY_LOSS);
    p.pass(10_000);
    let asked = p.asked();
    p.check(
        asked == 1,
        format!("reads the day, 10 s, no close: asked {asked}"),
    );
    for step in 0..100 {
        p.price = PRICE + step;
        p.pass(100);
    }
    let asked = p.asked();
    p.check(
        asked == 1,
        format!("10 s more, the price moving: asked {asked}"),
    );
    p.price = PRICE;
    p.trade(-10);
    p.pass(5_000);
    let asked = p.asked();
    p.check(
        asked == 2,
        format!("after one more close, 5 s: asked {asked}"),
    );

    let mut last = Probe::new("often");
    last.add(
        "last.js",
        "lock(\"Last\", { standing: true }, (ask) => { if (ask.last > 5) return { warn: `at ${ask.last}` }; });",
    );
    for step in 0..100 {
        last.price = PRICE + step;
        last.pass(100);
    }
    let asked = last.asked();
    last.check(
        (8..=11).contains(&asked),
        format!("reads the price, moving ten times a second for 10 s: asked {asked}"),
    );
    last.pass(2_000);
    let from = last.asked();
    last.pass(10_000);
    let asked = last.asked() - from;
    last.check(
        asked == 0,
        format!("the same price for 10 s: asked {asked}"),
    );
    p.seen.extend(last.seen);
    p.wrong.extend(last.wrong);

    let mut loops = Probe::new("often");
    loops.add("loops.js", &standing_only("Loops", "for (;;) {}"));
    loops.pass(20_000);
    let (asked, words) = (loops.asked(), loops.sentences());
    loops.check(
        asked <= 3,
        format!("an endless loop, 20 s, nothing changed: asked {asked}, {words}"),
    );
    p.seen.extend(loops.seen);
    p.wrong.extend(loops.wrong);
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn g_no_old_answer_is_left() {
    let _healthy = healthy();
    let mut p = Probe::new("old answers");
    p.add("day-loss.js", DAY_LOSS);
    p.trade(-150);
    p.until("held here", |b| b.padlock);

    // Another chart, live too.
    let plan = p.host.desk.runtime.tabs.plan_open();
    let second = tab_in(&p.host.desk.dir, "second", 20);
    p.host.desk.runtime.tabs.append(plan, second);
    p.host.desk.runtime.tabs.select(1);
    let now = p.buttons();
    p.check(!now.padlock, format!("another chart, same frame: {now:?}"));
    p.print(PRICE);
    let now = p.buttons();
    p.check(!now.padlock, format!("another chart, first print: {now:?}"));
    p.until("the same day holds it there", |b| b.padlock);
    p.host.desk.runtime.tabs.select(0);
    let now = p.buttons();
    p.check(!now.padlock, format!("back, same frame: {now:?}"));
    p.until("held here again", |b| b.padlock);

    // A recording has a day of its own.
    let plan = p.host.desk.runtime.tabs.plan_open();
    let mut third = tab_in(&p.host.desk.dir, "recording", 40);
    let paper: &mut TabPaper<PaperAccount> = &mut third.paper;
    paper
        .account_mut()
        .set_session_source(SessionSource::Replay);
    p.host.desk.runtime.tabs.append(plan, third);
    p.host.desk.runtime.tabs.select(2);
    let now = p.buttons();
    p.check(!now.padlock, format!("a recording, same frame: {now:?}"));
    p.pass(4_000);
    let (now, read) = (p.buttons(), p.read());
    p.check(
        now.blocked.is_none(),
        format!("a recording, 4 s on: {now:?} {read}"),
    );
    p.trade(-150);
    p.until("its own loss holds it", |b| b.padlock);
    p.host.desk.runtime.tabs.select(0);
    p.until("back on the live day", |b| b.padlock);

    // Another market on the chart in view.
    let paper: &mut TabPaper<PaperAccount> = &mut p.host.desk.runtime.active_tab_mut().paper;
    let _ = paper.set_symbol("OTHERUSDT");
    p.print(PRICE);
    let now = p.buttons();
    p.check(
        !now.padlock,
        format!("another market, first print: {now:?}"),
    );
    p.pass(2_500);
    let (now, read) = (p.buttons(), p.read());
    p.see(format!("another market, 2.5 s on: {now:?} {read}"));

    // Switched off, on a day without a trade.
    let mut off = Probe::new("switched off");
    off.add("hint.js", HINT_ONLY);
    off.until("held", |b| b.padlock);
    // A restart.
    off.host.desk.runtime.save_at_exit();
    off.host.restart(&off.home);
    off.count_the_asks(patient);
    let now = off.buttons();
    off.check(!now.padlock, format!("restarted, before a tick: {now:?}"));
    off.now_ms += 100;
    off.print(PRICE);
    let now = off.buttons();
    off.check(!now.padlock, format!("restarted, first print: {now:?}"));
    off.until("held again after the restart", |b| b.padlock);
    let answer = off.counts("hint.js", false);
    let now = off.buttons();
    off.check(
        !now.padlock,
        format!("switched off ({answer}), same frame: {now:?}"),
    );
    off.now_ms += 100;
    off.print(PRICE);
    let (now, read) = (off.buttons(), off.read());
    off.check(
        !now.padlock && read == Value::Null,
        format!("switched off, next print: {now:?} {read}"),
    );
    off.pass(3_000);
    let (now, words) = (off.buttons(), off.sentences());
    off.check(
        !now.padlock,
        format!("switched off, 3 s on: {now:?} {words}"),
    );
    p.seen.extend(off.seen);
    p.wrong.extend(off.wrong);
    p.finish();
}

#[test]
#[ignore = "run once already"]
fn h_brokers_and_the_native_lock() {
    let _healthy = healthy();
    let mut p = Probe::new("broker");
    for mode in [TradeMode::Demo, TradeMode::Real] {
        let mut one = Probe::new("broker");
        one.add(
            "shut.js",
            "lock(\"Shut\", { standing: true }, () => ({ refuse: \"shut\" }));",
        );
        one.until("held on SIM", |b| b.padlock);
        let (venue, _script) = broker(mode);
        one.account().attach_broker(venue);
        for later in [0, 100, 1_000, 3_000] {
            one.pass(later);
            let (now, read, words) = (one.buttons(), one.read(), one.sentences());
            let said = now.blocked.clone().unwrap_or_default();
            one.check(
                !now.padlock
                    && !said.contains("Shut")
                    && !now.hover.contains("Shut")
                    && read == Value::Null,
                format!("{mode:?}, {later} ms on: {now:?} {read} {words}"),
            );
        }
        let (told, _) = one.buy();
        one.check(
            told.starts_with("sent"),
            format!("{mode:?}, an order: {told}"),
        );
        let _ = one.account().detach_broker();
        one.until("back on SIM it holds", |b| b.padlock);
        p.seen.extend(one.seen);
        p.wrong.extend(one.wrong);
    }

    // The trading lock's cutoff, with and without scripts beside it.
    let warns = "lock(\"Mine\", { standing: true }, () => ({ warn: \"careful\" }));";
    let shuts = "lock(\"Mine\", { standing: true }, () => ({ refuse: \"shut\" }));";
    for native in [LockMode::Refuse, LockMode::Warn] {
        let mut shown = Vec::new();
        for beside in [None, Some(warns), Some(shuts)] {
            let mut one = Probe::new("native");
            one.trade(-100);
            let rules = LockRules {
                mode: native,
                cutoff: CutoffRule {
                    enabled: true,
                    at: ClockTime::hm(12, 0),
                    when_day_negative: true,
                    when_last_trade_lost: true,
                },
                ..LockRules::default()
            };
            let set = one.host.desk.runtime.lock.handle.set_rules(rules);
            one.see(format!("rules set: {}", set.is_ok()));
            // The rules start with the next date.
            one.at(1, 9, 0);
            one.trade(-100);
            if let Some(source) = beside {
                one.add("mine.js", source);
            }
            one.at(1, 12, 5);
            one.pass(3_000);
            let (now, read) = (one.buttons(), one.read());
            one.see(format!(
                "native {native:?}, beside {beside:?}: {now:?} {read}"
            ));
            shown.push(now);
            p.seen.extend(one.seen);
            p.wrong.extend(one.wrong);
        }
        if matches!(native, LockMode::Refuse) {
            p.check(
                shown[0].blocked.is_some()
                    && shown.iter().all(|now| now.blocked == shown[0].blocked),
                "the trading lock's refusal is shown whatever a script says",
            );
        } else {
            let says = |now: &Buttons| now.blocked.clone().unwrap_or_default();
            p.check(
                says(&shown[0]).is_empty()
                    && shown[1].blocked.is_none()
                    && shown[1].hover.contains("careful")
                    && says(&shown[2]).contains("Mine: shut"),
                "a trading lock that warns, beside a script that warns and one that refuses",
            );
        }
    }
    p.finish();
}

#[test]
fn i_the_tab_turns_to_another_market() {
    let _healthy = healthy();
    let mut p = Probe::new("market");
    p.add("day-loss.js", DAY_LOSS);
    p.trade(-150);
    p.until("held here", |b| b.padlock);
    for symbol in ["ETHUSDT", "TESTUSDT"] {
        let tab = p.host.desk.runtime.active_tab_mut();
        tab.core.symbol = symbol.to_owned();
        let _ = tab.maybe_switch_feed(&test_config());
        let now = p.buttons();
        p.see(format!("{symbol}, before a tick: {now:?}"));
        p.print(PRICE);
        let shown = p.account().symbol().to_owned();
        let (now, read) = (p.buttons(), p.read());
        p.check(
            !now.padlock && shown == symbol,
            format!("{symbol}, first print, the account is on {shown}: {now:?} {read}"),
        );
        p.pass(2_500);
        let (now, read) = (p.buttons(), p.read());
        p.check(
            now.padlock == (symbol == "TESTUSDT"),
            format!("{symbol}, 2.5 s on: {now:?} {read}"),
        );
        let (told, _) = p.buy();
        p.see(format!("{symbol}, an order: {told}"));
    }

    // Inputs set, then one tick: what the next frame paints.
    let mut c = Probe::new("inputs");
    c.add("lunch.js", LUNCH);
    c.at(0, 12, 30);
    c.until("held", |b| b.padlock);
    let input = json!({ "script": "lunch.js", "values": {
        "To": { "type": "str", "value": "12:10" },
    }});
    c.call("trade.lock.script.inputs.set", input);
    let (now, read) = (c.buttons(), c.read());
    c.see(format!("before a tick: {now:?} {read}"));
    c.now_ms += 16;
    c.print(PRICE);
    let (now, read) = (c.buttons(), c.read());
    c.check(!now.padlock, format!("the next tick: {now:?} {read}"));
    p.join(c);
    p.finish();
}

#[test]
fn j_stuck_and_endless_scripts() {
    let _alone = (STUCK_ALONE.write()).unwrap_or_else(PoisonError::into_inner);
    let mut p = Probe::new("stuck");
    let stuck = |n: usize| {
        let body = "const big = Array(1 << 16).fill(\"ab\"); for (;;) big.join(\",\");";
        standing_only(&format!("Stuck {n}"), body)
    };
    for many in [1, 6] {
        // The orders' answers are timed as in the app.
        let mut one = Probe::timed("stuck", Instant::now);
        for n in 0..many {
            one.add(&format!("stuck{n}.js"), &stuck(n));
        }
        one.add("hint.js", HINT_ONLY);
        for second in 1..=10 {
            let from = Instant::now();
            one.pass(1_000);
            let (now, took) = (one.buttons(), from.elapsed());
            one.see(format!(
                "{many} stuck, second {second}: held {}, asked {}, took {took:?}",
                now.padlock,
                one.asked()
            ));
        }
        let (now, read, words) = (one.buttons(), one.read(), one.sentences());
        one.check(
            now.padlock,
            format!("{many} stuck beside a healthy one: {now:?} {read} {words}"),
        );
        let mut sent = 0;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(50));
            one.pass(1_000);
            let (told, took) = one.buy();
            sent += u32::from(told.starts_with("sent"));
            one.see(format!("an order: {told} in {took:?}"));
        }
        one.check(sent >= 8, format!("{sent} of 10 orders went"));
        p.join(one);
    }

    let mut many = Probe::new("endless");
    for n in 0..15 {
        let source = standing_only(&format!("Loops {n}"), "for (;;) {}");
        many.add(&format!("loops{n}.js"), &source);
    }
    many.add("hint.js", HINT_ONLY);
    for second in 1..=6 {
        let from = Instant::now();
        many.pass(1_000);
        let (now, took) = (many.buttons(), from.elapsed());
        many.see(format!(
            "15 endless, second {second}: held {}, asked {}, took {took:?}",
            now.padlock,
            many.asked()
        ));
    }
    let (now, words) = (many.buttons(), many.sentences());
    many.check(
        now.padlock,
        format!("15 endless beside a healthy one: {now:?} {words}"),
    );
    p.join(many);

    // No print comes, so nothing changes at all, a price's time included.
    for (name, body) in [
        ("endless", "for (;;) {}"),
        (
            "a side read",
            "return ask.side ? { refuse: \"x\" } : undefined;",
        ),
        ("a throw", "throw new Error(\"boom\");"),
    ] {
        let mut still = Probe::new("still");
        still.add("x.js", &standing_only("X", body));
        still.pass(2_000);
        let from = still.asked();
        for _ in 0..200 {
            still.now_ms += 100;
            crate::metrics::pin_wall_clock(Some(still.now_ms));
            still.host.desk.runtime.drain_tabs(&test_config());
            still.settle();
        }
        let asked = still.asked() - from;
        still.check(
            asked <= 1,
            format!("{name}, 20 s without a print: asked {asked} more times"),
        );
        p.join(still);
    }
    p.finish();
}
