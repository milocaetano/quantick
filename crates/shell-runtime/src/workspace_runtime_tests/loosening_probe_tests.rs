//! Throwaway: an outside look at how a change of a lock script's input counts.
//! Real scripts, real simulator orders on two live charts of two assets and one
//! recording; what is in force is read from what the script answers an order.

use std::collections::BTreeSet;

use quantick_engine::civil::TzOffset;
use quantick_engine::{Side, Trade};
use quantick_indicators::InputValue;
use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::report::SessionSource;
use quantick_session::lock_watch::inputs::InputChange;
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::lock_calls_tests::Host;
use super::lock_count_tests::healthy;
use super::*;

/// Refuses an order of 7, and says every input; lets the others go.
const TELL: &str = r#"lock("Tell", {}, (ask) => {
  if (ask.kind !== "entry" || Number(ask.quantity) !== 7) return;
  return { refuse: `most=${most};floor=${floor};risky=${risky};guard=${guard};until=${until};from=${from};plain=${plain};name=${name};` };
});
const most = input.float("Most", 5, { key: "most", looser: "up", perAsset: true, min: 0, max: 100 });
const floor = input.int("Floor", 10, { key: "floor", looser: "down", perAsset: true });
const risky = input.bool("Risky", false, { key: "risky", looser: "up" });
const guard = input.bool("Guard", true, { key: "guard", looser: "down", perAsset: true });
const until = input.time("Until", "12:00", { key: "until", looser: "up", perAsset: true });
const from = input.time("From", "09:00", { key: "from", looser: "down" });
const plain = input.float("Plain", 3, { key: "plain", perAsset: true });
const name = input.string("Name", "a", { key: "name" });
"#;

const NAMES: [&str; 8] = [
    "most", "floor", "risky", "guard", "until", "from", "plain", "name",
];
const PER_ASSET: [&str; 5] = ["most", "floor", "guard", "until", "plain"];
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// 2026-12-28 at midnight, UTC.
const MIDNIGHT: i64 = 1_798_416_000_000;
const RECORDED: i64 = MIDNIGHT - 200 * DAY;
const A: usize = 0;
const B: usize = 1;
const REC: usize = 2;

type Values = BTreeMap<String, String>;

fn options(name: &str) -> &'static [&'static str] {
    match name {
        "most" => &["0", "2", "4", "5", "6", "9"],
        "floor" => &["5", "8", "10", "12", "15"],
        "risky" | "guard" => &["true", "false"],
        "until" => &["10:00", "12:00", "15:30"],
        "from" => &["08:00", "09:00", "11:00"],
        "plain" => &["1", "3", "8"],
        _ => &["a", "b"],
    }
}

/// How loose a value is; `None` where the input does not say.
fn loose(name: &str, value: &str) -> Option<f64> {
    let number = || value.parse::<f64>().expect("a number");
    let minutes = || {
        let (hours, minutes) = value.split_once(':').expect("a time");
        hours.parse::<f64>().expect("hours") * 60.0 + minutes.parse::<f64>().expect("minutes")
    };
    let flag = f64::from(u8::from(value == "true"));
    match name {
        "most" => Some(number()),
        "floor" => Some(-number()),
        "risky" => Some(flag),
        "guard" => Some(1.0 - flag),
        "until" => Some(minutes()),
        "from" => Some(-minutes()),
        _ => None,
    }
}

/// What the table leaves in force of `before` once `asked` waits.
fn stricter(name: &str, before: &str, asked: &str) -> String {
    match (loose(name, before), loose(name, asked)) {
        (Some(was), Some(now)) if now < was => asked.to_owned(),
        _ => before.to_owned(),
    }
}

fn typed(name: &str, value: &str) -> InputValue {
    match name {
        "most" | "plain" | "size" => InputValue::Float(value.parse().expect("a float")),
        "floor" => InputValue::Int(value.parse().expect("an int")),
        "risky" | "guard" => InputValue::Bool(value == "true"),
        _ => InputValue::Str(value.to_owned()),
    }
}

fn wire(name: &str, value: &str) -> Value {
    match typed(name, value) {
        InputValue::Float(_) => json!({ "type": "float", "value": value }),
        InputValue::Int(value) => json!({ "type": "int", "value": value }),
        InputValue::Bool(value) => json!({ "type": "bool", "value": value }),
        _ => json!({ "type": "str", "value": value }),
    }
}

type Change<'a> = (&'a str, Option<&'a str>);

struct App {
    host: Host,
    home: ScratchDir,
    script: &'static str,
    now: i64,
    recorded: i64,
    prints: u64,
    price: i64,
}

impl App {
    /// `source` counts, on a quiet morning.
    fn open(script: &'static str, source: &str) -> Self {
        let home = ScratchDir::new("loosening-probe");
        let host = Host::open(&home);
        let mut app = Self {
            host,
            home,
            script,
            now: MIDNIGHT + 9 * HOUR,
            recorded: RECORDED + 9 * HOUR,
            prints: 0,
            price: 1_000,
        };
        app.host.desk.runtime.tz = TzOffset::new(0);
        app.add_tabs();
        app.all_print();
        app.text(source);
        app.call("watch", json!({})).expect("watched");
        app.call("count", json!({ "counts": true }))
            .expect("counts");
        app
    }

    /// Put `source` in the library, as an agent's save does.
    fn text(&mut self, source: &str) {
        self.home.write(format!("library/{}", self.script), source);
    }

    fn add_tabs(&mut self) {
        let desk = &mut self.host.desk;
        for (name, first, symbol, source) in [
            ("other", 20, "ETHUSDT", SessionSource::Live),
            ("recording", 30, "TESTUSDT", SessionSource::Replay),
        ] {
            let plan = desk.runtime.tabs.plan_open();
            let now = Now {
                at: Instant::now(),
                wall_ms: 0,
            };
            let folder = desk.dir.join(name);
            let port = FakePort::default();
            let mut tab: TestTab = Tab::new(
                first,
                "binance".into(),
                symbol.into(),
                TICK.of(50),
                port,
                folder,
                now,
            );
            let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
            account.set_session_source(source);
            desk.runtime.tabs.append(plan, tab);
        }
    }

    fn call(&mut self, name: &str, mut input: Value) -> Result<Value, String> {
        input["script"] = json!(self.script);
        if name == "answers" {
            input = json!({ "limit": 1 });
        }
        let id = format!("trade.lock.script.{name}");
        self.host.invoke(&id, &input).map_err(|(words, _)| words)
    }

    fn account(&mut self, tab: usize) -> &mut PaperAccount {
        let tab = self.host.desk.runtime.tabs.runtime_mut(tab);
        tab.paper.account_mut().borrow_mut()
    }

    fn print(&mut self, tab: usize) {
        self.prints += 1;
        self.now += 10;
        self.recorded += 10;
        crate::metrics::pin_wall_clock(Some(self.now));
        let print = Trade {
            agg_id: self.prints,
            timestamp_ms: if tab == REC { self.recorded } else { self.now },
            price: Decimal::from(self.price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let runtime = &mut self.host.desk.runtime;
        let events = &mut runtime.tabs.runtime_mut(tab).port.events;
        events.push_back(FeedEvent::LiveBatch(vec![print]));
        runtime.drain_tabs(&test_config());
    }

    fn all_print(&mut self) {
        for tab in [A, B, REC] {
            self.print(tab);
        }
    }

    fn restart(&mut self) {
        self.host.restart(&self.home);
        self.add_tabs();
        self.all_print();
    }

    fn quiet(&self) -> bool {
        self.host.desk.runtime.lock.handle.edit_day().takes_edits
    }

    /// Until the day is read again after a start.
    fn settle(&mut self, quiet: bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.quiet() != quiet && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
            self.print(A);
        }
        assert_eq!(self.quiet(), quiet, "the day, as this test counts it");
    }

    fn asset(&mut self, tab: usize) -> String {
        self.account(tab).lock_at().asset.to_owned()
    }

    fn buy(&mut self, tab: usize, quantity: i64) -> Result<(), String> {
        let order = OrderIntent::market(Side::Buy, Decimal::from(quantity));
        match self.account(tab).try_place_intent(order) {
            Ok(_) => Ok(()),
            Err(EntryRefusal::Lock(why)) => Err(why.sentence),
            Err(other) => panic!("{other:?}"),
        }
    }

    /// A round trip.
    fn trade(&mut self, tab: usize) {
        self.buy(tab, 1).expect("one goes");
        self.print(tab);
        let _ = self.account(tab).flatten();
        self.print(tab);
        assert!(self.account(tab).is_flat(), "closed");
    }

    /// Every input's value as an order on `tab` meets it now.
    fn told(&mut self, tab: usize) -> Values {
        let said = self.buy(tab, 7).expect_err("seven are always refused");
        let said = said
            .strip_prefix("Tell: ")
            .unwrap_or_else(|| panic!("{said}"));
        (said.split(';').filter_map(|part| part.split_once('=')))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    fn try_set(
        &mut self,
        agent: bool,
        asset: Option<&str>,
        changes: &[Change<'_>],
    ) -> Result<(), String> {
        if agent {
            let values: BTreeMap<_, _> = (changes.iter())
                .map(|(name, value)| (*name, value.map(|value| wire(name, value))))
                .collect();
            let input = json!({ "asset": asset, "values": values });
            return self.call("inputs.set", input).map(|_| ());
        }
        let changes: Vec<_> = (changes.iter())
            .map(|(name, value)| InputChange {
                name: (*name).to_owned(),
                asset: asset.map(str::to_owned),
                value: value.map(|value| typed(name, value)),
            })
            .collect();
        let locks = &mut self.host.desk.runtime.watched_locks;
        let set = locks.set_inputs(self.script, &changes, false);
        set.map(|_| ()).map_err(|refusal| refusal.to_string())
    }

    fn set(&mut self, agent: bool, asset: Option<&str>, changes: &[Change<'_>]) {
        let set = self.try_set(agent, asset, changes);
        set.unwrap_or_else(|why| panic!("{asset:?} {changes:?}: {why}"));
    }

    fn row(&mut self) -> Value {
        self.call("answers", json!({})).expect("reads")["locks"][0].clone()
    }

    fn waits(&mut self) -> bool {
        self.row()["waits_until_next_session"] == true
    }

    /// The values asked for, as `row` lists them for `asset`.
    fn wanted(row: &Value, asset: &str) -> Values {
        let inputs = row["inputs"].as_array().expect("a list");
        let value = |input: &Value| {
            let own = &input["assets"][asset];
            let value = if own.is_null() { &input["value"] } else { own };
            let value = &value["value"];
            (value.as_str()).map_or_else(|| value.to_string(), str::to_owned)
        };
        (inputs.iter())
            .map(|input| {
                (
                    input["name"].as_str().expect("a name").to_owned(),
                    value(input),
                )
            })
            .collect()
    }

    /// The next date, at nine.
    fn next_day(&mut self) {
        self.now = self.now - self.now.rem_euclid(DAY) + DAY + 9 * HOUR;
        self.all_print();
    }
}

/// xorshift; the same days every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).expect("fits") % sides
    }
}

/// Random days: agent and trader set values, in common, for one asset or back to
/// none, between trades, restarts and midnights. Each result is held against the
/// table, worked out here from what the calls list and the orders meet.
#[test]
fn random_days_go_by_the_table() {
    let _healthy = healthy();
    let mut bad: Vec<String> = Vec::new();
    let mut odd: Vec<String> = Vec::new();
    let mut seen = [0_usize; 4];
    for seed in 1..=8_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut app = App::open("tell.js", TELL);
        let assets = [app.asset(A), app.asset(B)];
        assert_ne!(assets[0], assets[1]);
        assert_eq!(app.asset(REC), assets[0]);
        let mut held: BTreeSet<(Option<usize>, &str)> = BTreeSet::new();
        let (mut traded, mut rec_traded) = (false, false);
        let mut trace: Vec<String> = Vec::new();
        for step in 0..90 {
            let before = [app.told(A), app.told(B), app.told(REC)];
            let act = dice.roll(20);
            let mut setting: Option<(bool, Option<usize>, Vec<Change<'_>>)> = None;
            let note = match act {
                0 => {
                    app.trade(dice.roll(2));
                    traded = true;
                    "trade live".to_owned()
                }
                1 => {
                    app.trade(REC);
                    rec_traded = true;
                    "trade recording".to_owned()
                }
                2 | 3 => {
                    app.next_day();
                    traded = false;
                    held.clear();
                    "next day".to_owned()
                }
                4 => {
                    app.recorded += DAY;
                    app.print(REC);
                    rec_traded = false;
                    "next recorded day".to_owned()
                }
                5 => {
                    app.restart();
                    rec_traded = false;
                    "restart".to_owned()
                }
                _ => {
                    let agent = dice.roll(3) != 0;
                    let of = [None, Some(A), Some(B)][dice.roll(3)];
                    let names: &[&'static str] = if of.is_some() { &PER_ASSET } else { &NAMES };
                    let mut changes: Vec<Change<'_>> = Vec::new();
                    for _ in 0..=dice.roll(2) {
                        let name = names[dice.roll(names.len())];
                        if changes.iter().any(|(there, _)| *there == name) {
                            continue;
                        }
                        let of = options(name);
                        let value = (dice.roll(4) != 0).then(|| of[dice.roll(of.len())]);
                        changes.push((name, value));
                    }
                    let asset = of.map(|at| assets[at].as_str());
                    app.set(agent, asset, &changes);
                    let who = if agent { "agent" } else { "trader" };
                    let note = format!("{who} {asset:?} {changes:?}");
                    for (name, _) in &changes {
                        let name = NAMES.into_iter().find(|own| own == name).expect("one");
                        if agent {
                            held.insert((of, name));
                        } else {
                            held.remove(&(of, name));
                        }
                    }
                    setting = Some((agent, of, changes));
                    note
                }
            };
            app.settle(!traded);
            trace.push(format!("{note}{}", if traded { " [traded]" } else { "" }));
            let after = [app.told(A), app.told(B), app.told(REC)];
            let row = app.row();
            let wanted = [0, 1].map(|at| App::wanted(&row, &assets[at]));
            let from = trace.len().saturating_sub(9);
            let say = |list: &mut Vec<String>, tab: &str, name: &str, words: String| {
                if list.len() < 25 {
                    let path = trace[from..].join(" / ");
                    list.push(format!(
                        "seed {seed} step {step} {tab} {name}: {words} <- {path}"
                    ));
                }
            };
            for (at, tab) in [(A, "A"), (B, "B")] {
                for name in NAMES {
                    let (b, a, w) = (&before[at][name], &after[at][name], &wanted[at][name]);
                    let words = format!("before {b}, asked {w}, now {a}");
                    let touched = setting.as_ref().filter(|(_, of, changes)| {
                        of.is_none_or(|of| of == at) && changes.iter().any(|(own, _)| *own == name)
                    });
                    match (&setting, touched) {
                        (Some((agent, of, changes)), Some(_)) => {
                            let waits = *agent
                                || traded
                                || (of.is_none() && held.contains(&(Some(at), name)));
                            let taken_back = changes.contains(&(name, None));
                            let unsure = of.is_some() && taken_back && held.contains(&(None, name));
                            let expected = if waits {
                                stricter(name, b, w)
                            } else {
                                w.clone()
                            };
                            seen[usize::from(*agent) * 2 + usize::from(traded)] += 1;
                            if *a != expected && !(unsure && !waits) {
                                let looser = match (loose(name, a), loose(name, &expected)) {
                                    (Some(a), Some(expected)) => a > expected,
                                    _ => true,
                                };
                                let words = format!("{words}, the table {expected}");
                                let list = if looser { &mut bad } else { &mut odd };
                                say(list, tab, name, words);
                            }
                        }
                        (None, _) if note == "next day" => {
                            if a != w {
                                say(&mut bad, tab, name, format!("{words} after midnight"));
                            }
                        }
                        _ => {
                            if a != b {
                                say(&mut bad, tab, name, format!("{words}, and nothing set it"));
                            }
                        }
                    }
                    if a != w && row["waits_until_next_session"] != true {
                        say(
                            &mut bad,
                            tab,
                            name,
                            format!("{words}, and nothing says it waits"),
                        );
                    }
                }
            }
            for name in NAMES {
                let (b, a, w) = (&before[REC][name], &after[REC][name], &wanted[A][name]);
                let live = &after[A][name];
                let words = format!("before {b}, asked {w}, live {live}, now {a}");
                let agent = setting.as_ref().is_some_and(|(agent, ..)| *agent);
                let over = |one: &str, other: &str| match (loose(name, one), loose(name, other)) {
                    (Some(one), Some(other)) => one > other,
                    _ => one != other,
                };
                let fresh = ["restart", "next recorded day"].contains(&note.as_str());
                if (rec_traded || agent) && !fresh && over(a, b) && a != live {
                    say(&mut bad, "recording", name, format!("{words}: looser"));
                }
                if fresh && a != w && a != live {
                    say(&mut bad, "recording", name, format!("{words}: neither"));
                }
                let input = (row["inputs"].as_array().expect("a list").iter())
                    .find(|input| input["name"] == name)
                    .expect("listed");
                let common = input["assets"][assets[A].as_str()].is_null();
                let kept =
                    held.contains(&(Some(A), name)) || (common && held.contains(&(None, name)));
                if fresh && kept && over(a, live) && loose(name, a).is_some() {
                    say(
                        &mut bad,
                        "recording",
                        name,
                        format!("{words}: escapes the hold"),
                    );
                }
            }
        }
    }
    assert!(seen.iter().all(|count| *count > 20), "{seen:?}");
    assert!(
        bad.is_empty() && odd.is_empty(),
        "LOOSER THAN THE TABLE {}:\n{}\nSTRICTER THAN BOTH {}:\n{}",
        bad.len(),
        bad.join("\n"),
        odd.len(),
        odd.join("\n")
    );
}

/// The ways an agent has around a value, on a day with a trade: none lets more
/// through that day, on either asset, and the next day goes by what was asked.
#[test]
fn on_a_traded_day_no_way_around_a_value_lets_more_through() {
    let _healthy = healthy();
    let flipped = TELL.replace(
        "key: \"most\", looser: \"up\"",
        "key: \"most\", looser: \"down\"",
    );
    let wider = TELL.replace("\"Most\", 5", "\"Most\", 50");
    let renamed = TELL.replace("key: \"most\"", "key: \"most2\"");
    let mute = TELL.replace("refuse: `most", "warn: `most");
    assert!(
        [&flipped, &wider, &renamed, &mute]
            .iter()
            .all(|text| **text != TELL)
    );
    let edit = |app: &mut App, text: &str| {
        app.text(text);
        app.call("watch", json!({})).expect("a lock");
    };
    let count = |app: &mut App, counts: bool| {
        app.call("count", json!({ "counts": counts }))
            .expect("listed");
    };
    let nine: &[Change<'_>] = &[("most", Some("9"))];
    let ways = [
        "in steps",
        "off, set, on",
        "stopped, watched, set, on",
        "a text whose looser is the other way",
        "a text with a wider default",
        "a text with another key",
        "a text that only warns",
        "through both assets",
        "an asset's stricter value taken back",
    ];
    let act = |way: usize, app: &mut App| match way {
        0 => {
            for value in ["6", "4", "5", "9"] {
                app.set(true, None, &[("most", Some(value))]);
            }
        }
        1 => {
            count(app, false);
            app.set(true, None, nine);
            count(app, true);
        }
        2 => {
            app.call("stop", json!({})).expect("listed");
            app.call("watch", json!({})).expect("a lock");
            app.set(true, None, nine);
            count(app, true);
        }
        3 => {
            edit(app, &flipped);
            app.set(true, None, nine);
        }
        4 => edit(app, &wider),
        5 => {
            edit(app, &renamed);
            app.set(true, None, &[("floor", Some("5"))]);
        }
        6 => edit(app, &mute),
        7 => {
            for tab in [A, B] {
                let asset = app.asset(tab);
                app.set(true, Some(&asset), nine);
            }
        }
        _ => {
            let asset = app.asset(A);
            app.set(true, Some(&asset), &[("most", Some("2"))]);
            assert_eq!(app.told(A)["most"], "2");
            app.set(true, Some(&asset), &[("most", None)]);
            assert_eq!(app.told(A)["most"], "2", "taken back");
            app.set(true, None, nine);
        }
    };
    let mut bad = Vec::new();
    for (at, way) in ways.into_iter().enumerate() {
        for restart in [false, true] {
            let mut app = App::open("tell.js", TELL);
            app.set(false, None, &[("most", Some("4"))]);
            app.trade(B);
            app.trade(REC);
            app.settle(false);
            act(at, &mut app);
            if restart {
                app.restart();
                app.settle(false);
            }
            let tabs: &[usize] = if restart { &[A, B] } else { &[A, B, REC] };
            for tab in tabs {
                let most = match app.buy(*tab, 7) {
                    Err(said) => said,
                    Ok(()) => "it went".to_owned(),
                };
                let value = (most.split_once("most=")).and_then(|(_, said)| said.split(';').next());
                let value = value.and_then(|value| value.parse::<f64>().ok());
                if !value.is_some_and(|value| value <= 4.0) || !most.contains("floor=10") {
                    bad.push(format!("{way}, restart {restart}, tab {tab}: {most}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Refuses entries over its size and after its time.
const SIZE: &str = r#"lock("Size", {}, (ask) => {
  if (ask.clock >= until) return { refuse: `after ${until}` };
  if (Number(ask.quantity) > size) return { refuse: `over ${size}` };
});
const size = input.float("Size", 5, { key: "size", looser: "up", perAsset: true });
const until = input.time("Until", "12:00", { key: "until", looser: "up" });
"#;

fn bracket(stop: i64) -> Bracket {
    Bracket::whole(Some(Decimal::from(stop)), None)
}

/// Every way out goes in the very tick a value was tightened, or a looser one was
/// left waiting; an entry within the value goes too, and one over it does not.
#[test]
fn no_exit_waits_and_what_fits_goes() {
    let _healthy = healthy();
    let mut bad = Vec::new();
    for agent in [false, true] {
        for (size, over_none) in [("0", true), ("4", false), ("9", false)] {
            for exit in 0..6 {
                let case = format!("agent {agent}, size {size}, exit {exit}");
                let mut app = App::open("size.js", SIZE);
                let two = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(bracket(900));
                app.account(A).try_place_intent(two).expect("it fits");
                app.print(A);
                let one = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(800));
                let one = one.with_bracket(bracket(700));
                app.account(A).try_place_intent(one).expect("it fits");
                app.settle(false);
                let asset = app.asset(A);
                app.set(agent, Some(&asset), &[("size", Some(size))]);
                let account = app.account(A);
                let resting = (account.working_orders().iter())
                    .find(|order| !order.is_protective())
                    .map(|order| order.id)
                    .expect("it rests");
                let went = match exit {
                    0 => !account.close_position().is_empty(),
                    1 => !account.flatten().is_empty(),
                    2 => !account.close_half(Decimal::ONE).is_empty(),
                    3 => !account.cancel_order(resting).is_empty(),
                    4 => account
                        .set_position_bracket(Some(Decimal::from(950)), None)
                        .is_ok(),
                    _ => account.set_order_bracket(resting, bracket(750)).is_ok(),
                };
                if !went {
                    bad.push(format!("{case}: held up"));
                }
                app.print(A);
                let open = app.account(A).position_summary().map(|open| open.quantity);
                let left = match exit {
                    0 | 1 => None,
                    2 => Some(Decimal::ONE),
                    _ => Some(Decimal::TWO),
                };
                if open != left {
                    bad.push(format!("{case}: {open:?} is left"));
                }
                // A sell of what is held reduces, also at size 0.
                if exit == 4 {
                    let sell = OrderIntent::market(Side::Sell, Decimal::ONE);
                    if let Err(why) = app.account(A).try_place_intent(sell) {
                        bad.push(format!("{case}: a sell of one held: {why:?}"));
                    }
                }
                let four = app.buy(A, 4);
                if four.is_err() != over_none {
                    bad.push(format!("{case}: buying 4: {four:?}"));
                }
                if app.buy(A, 6).is_ok() {
                    bad.push(format!("{case}: 6 went over 5"));
                }
                // The other asset goes by the common value still.
                if let Err(why) = app.buy(B, 5) {
                    bad.push(format!("{case}: 5 on the other asset: {why}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A time an agent moves later waits for midnight in the app's zone, with the app
/// open, closed over it, or holding a position; the trader's does not wait.
#[test]
fn a_later_time_waits_for_midnight_in_the_apps_zone() {
    let _healthy = healthy();
    for zone in [-180_i32, 0, 540] {
        for over in ["open", "closed", "holding"] {
            let case = format!("zone {zone}, {over}");
            let mut app = App::open("size.js", SIZE);
            app.host.desk.runtime.tz = TzOffset::new(zone);
            let local = |day: i64, hour: i64, minute: i64| {
                MIDNIGHT + day * DAY + hour * HOUR + (minute - i64::from(zone)) * 60_000
            };
            app.now = local(1, 11, 0);
            app.recorded = RECORDED + DAY + 9 * HOUR - i64::from(zone) * 60_000;
            app.all_print();
            app.settle(true);
            app.set(true, None, &[("until", Some("15:00")), ("size", Some("3"))]);
            assert!(app.waits(), "{case}");
            app.now = local(1, 11, 58);
            app.all_print();
            assert!(
                app.buy(A, 4).is_err(),
                "{case}: the tighter size of one call"
            );
            app.now = local(1, 12, 30);
            app.all_print();
            let refused = app.buy(A, 1).expect_err(&case);
            assert!(refused.contains("after 12:00"), "{case}: {refused}");
            assert!(app.buy(REC, 1).is_ok(), "{case}: nine o'clock there");
            if over == "holding" {
                app.now = local(1, 12, 31);
                // The trader's own, on a quiet day, frees it.
                app.set(false, None, &[("until", Some("15:00"))]);
                assert!(app.buy(A, 1).is_ok(), "{case}: his own");
                app.print(A);
                app.set(true, None, &[("until", Some("16:00"))]);
            }
            app.now = local(1, 23, 59);
            app.all_print();
            assert!(app.waits(), "{case}: a minute to midnight");
            if over == "closed" {
                app.now = local(2, 0, 1);
                app.restart();
            }
            app.now = local(2, 0, 2);
            app.all_print();
            assert!(!app.waits(), "{case}: the next date");
            app.now = local(2, 14, 0);
            app.all_print();
            let bought = app.buy(A, 1);
            assert!(bought.is_ok(), "{case}: {bought:?}");
            assert!(app.buy(A, 4).is_err(), "{case}: the size stays");
        }
    }
}

/// What a call answers: refusals change nothing, a lock only watched takes a value
/// at once on any day, and an undone change waits for nothing.
#[test]
fn the_calls_say_what_waits_and_a_refusal_changes_nothing() {
    let _healthy = healthy();
    let mut app = App::open("tell.js", TELL);
    let row = app.row();
    let said: Vec<_> = (row["inputs"].as_array().expect("a list").iter())
        .map(|input| input["looser"].as_str().unwrap_or("-").to_owned())
        .collect();
    assert_eq!(said, ["up", "down", "up", "down", "up", "down", "-", "-"]);
    let checked = app.host.invoke("script.check", &json!({ "source": TELL }));
    let checked = checked.unwrap_or_else(|_| {
        let input = json!({ "source": TELL, "role": "lock" });
        app.host.invoke("script.check", &input).expect("checks")
    });
    let summary = checked["summary"].as_str().expect("a summary");
    assert!(
        summary.contains("as a looser one: plain, name."),
        "{summary}"
    );

    let before = app.told(A);
    let asset = app.asset(A);
    for (of, changes) in [
        (None, vec![("most", Some("2")), ("until", Some("9:30"))]),
        (None, vec![("most", Some("101"))]),
        (None, vec![("most", Some("2")), ("nowhere", Some("x"))]),
        (Some("NOWHERE"), vec![("most", Some("2"))]),
        (
            Some(asset.as_str()),
            vec![("most", Some("2")), ("risky", Some("true"))],
        ),
    ] {
        for agent in [true, false] {
            let refused = app.try_set(agent, of, &changes);
            assert!(refused.is_err(), "{of:?} {changes:?}");
            assert_eq!(app.told(A), before, "{of:?} {changes:?}");
        }
    }
    assert!(!app.waits());

    // A looser value and its undoing, a tighter one and a looser one in a call.
    app.set(true, None, &[("most", Some("9"))]);
    assert!(app.waits());
    app.set(true, None, &[("most", None)]);
    assert!(!app.waits(), "back at the default, which counts");
    app.set(true, None, &[("most", Some("1")), ("guard", Some("false"))]);
    let now = app.told(B);
    assert_eq!((&*now["most"], &*now["guard"]), ("1", "true"));
    assert!(app.waits());
    // The trader sets one of them himself: that one is his, the other waits on.
    app.set(false, None, &[("most", Some("8"))]);
    let now = app.told(B);
    assert_eq!((&*now["most"], &*now["guard"]), ("8", "true"));
    app.set(false, None, &[("guard", Some("false"))]);
    assert_eq!(app.told(B)["guard"], "false");
    assert!(!app.waits());

    // Only watched, on a day with a trade: at once, for the agent too.
    let mut app = App::open("tell.js", TELL);
    app.call("count", json!({ "counts": false }))
        .expect("listed");
    app.trade(A);
    app.settle(false);
    app.set(true, None, &[("most", Some("9")), ("plain", Some("8"))]);
    assert!(!app.waits());
    app.call("count", json!({ "counts": true }))
        .expect("listed");
    assert_eq!(app.told(A)["most"], "9");
    // It counts now, on a traded day.
    app.set(false, None, &[("most", Some("10"))]);
    assert_eq!(app.told(A)["most"], "9");
    app.set(false, None, &[("most", Some("3"))]);
    assert_eq!(app.told(A)["most"], "3");
}

/// Always fails: prints what comes of the ways that are open on purpose, or that
/// the goal does not settle, for the report.
#[test]
fn observations() {
    let _healthy = healthy();
    let mut log = Vec::new();
    let mut see = |what: &str, app: &mut App| {
        let mut tab = |tab| match app.buy(tab, 7) {
            Err(said) => said,
            Ok(()) => "seven went".to_owned(),
        };
        let (live, recording) = (tab(A), tab(REC));
        let waits = app.waits();
        log.push(format!(
            "{what}\n    live {live}\n    recording {recording}\n    waits {waits}"
        ));
    };
    let edit = |app: &mut App, text: &str| {
        app.text(text);
        app.call("watch", json!({})).expect("a lock");
    };
    let count = |app: &mut App, counts: bool| {
        app.call("count", json!({ "counts": counts }))
            .expect("listed");
    };
    let quiet = |values: &[Change<'_>]| {
        let mut app = App::open("tell.js", TELL);
        app.set(false, None, &[("most", Some("4"))]);
        if !values.is_empty() {
            app.set(true, None, values);
        }
        app
    };

    let mut app = quiet(&[("floor", Some("5"))]);
    edit(
        &mut app,
        &TELL
            .replace("\"Floor\", 10", "\"Floor\", 1")
            .replace("\"Plain\", 3", "\"Plain\", 99"),
    );
    see(
        "quiet, agent: floor asked 5 and held, then a text with other defaults of floor and plain",
        &mut app,
    );

    let mut app = quiet(&[]);
    edit(
        &mut app,
        &TELL.replace(
            "\"Most\", 5, { key: \"most\", looser: \"up\"",
            "\"Most\", 5, { key: \"most\", looser: \"down\"",
        ),
    );
    app.set(true, None, &[("most", Some("9"))]);
    see(
        "quiet, agent: a text whose most is looser down, then most 9",
        &mut app,
    );

    let mut app = quiet(&[("most", Some("9"))]);
    edit(&mut app, &format!("{TELL}// edited"));
    see(
        "quiet, agent: most 9 held at 4, then a text with only a remark more",
        &mut app,
    );
    count(&mut app, false);
    count(&mut app, true);
    see("the same, then off and on", &mut app);

    let mut app = quiet(&[]);
    app.trade(B);
    count(&mut app, false);
    app.set(true, None, &[("most", Some("9"))]);
    count(&mut app, true);
    see("traded, agent: off, most 9, on", &mut app);
    app.set(false, None, &[("name", Some("b"))]);
    see("the same, then the trader sets only the name", &mut app);

    let mut app = quiet(&[("most", Some("9"))]);
    app.host.desk.runtime.tz = TzOffset::new(840);
    app.now += 2 * HOUR;
    app.all_print();
    see(
        "quiet, agent: most 9 held at 4, then the app's time zone set to +14 h",
        &mut app,
    );

    let mut app = quiet(&[("most", Some("9"))]);
    app.host.restart(&app.home);
    let tried = [
        app.try_set(true, None, &[("most", Some("3"))]),
        app.try_set(true, None, &[("floor", Some("12"))]),
        app.try_set(true, None, &[("floor", Some("1"))]),
    ];
    log.push(format!("just started, no date yet, most 9 held at 4; agent sets most 3, floor 12, floor 1: {tried:?}"));

    let mut app = quiet(&[("most", Some("9"))]);
    app.trade(A);
    let answered = app.call("answers", json!({})).expect("reads");
    log.push(format!(
        "what answers tells while most 9 waits and 4 counts: {}",
        answered["locks"][0]["inputs"][0]
    ));
    log.push(format!("counting_today {}", answered["counting_today"]));
    let set = app.call(
        "inputs.set",
        json!({ "values": { "most": wire("most", "10") } }),
    );
    log.push(format!(
        "and what inputs.set answers: {}",
        set.expect("sets")
    ));
    panic!("OBSERVATIONS\n{}", log.join("\n"));
}
