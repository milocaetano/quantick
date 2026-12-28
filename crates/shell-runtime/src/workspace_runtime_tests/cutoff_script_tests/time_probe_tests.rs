//! Throwaway probe of `input.time` and what `script.api` says of counting.
use std::io::Write as _;

use quantick_stores::watched_locks::FILE;
use serde_json::Value;

use super::*;

#[derive(Default)]
struct Log(Vec<String>);

pub(in super::super) fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "PROBE| {text}");
}

impl Log {
    fn check(&mut self, good: bool, what: &str) {
        say(&format!("{} {what}", if good { "ok  " } else { "FAIL" }));
        if !good {
            self.0.push(what.to_owned());
        }
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.0.is_empty(), "{:#?}", self.0);
        }
    }
}

const NAME: &str = "lunch.js";
const LUNCH: &str = r#"lock("Lunch", {}, (ask) => {
  if (ask.kind !== "entry" && ask.kind !== "reprice") return;
  if (ask.clock.unknown) return { refuse: `the time is not known: ${ask.clock.unknown}` };
  if (ask.clock >= from && ask.clock < until) return { refuse: `now ${ask.clock}, ${typeof from} ${from} to ${until}` };
});
const from = input.time("From", "12:00");
const until = input.time("Until", "13:00");
"#;

fn app_in(home: ScratchDir) -> App {
    let mut host = Host::open(&home);
    host.desk.runtime.tz = TzOffset::new(HOME_ZONE);
    App {
        host,
        home,
        native: false,
        tab: 0,
        zone: HOME_ZONE,
        now_ms: 0,
        wall_ms: None,
        price: PRICE,
        prints: 0,
        printed_ms: 0,
    }
}

type Said = Result<Value, (String, bool)>;

impl App {
    fn ask(&mut self, call: &str, input: Value) -> Said {
        self.host.invoke(call, &input)
    }
    fn save_and_watch(&mut self, source: &str) -> Value {
        let input = json!({"name": NAME, "source": source, "role": "lock", "replace": true});
        let saved = self.ask("script.save", input).expect("saved");
        say(&format!("save: {saved}"));
        self.ask("trade.lock.script.watch", json!({ "script": NAME }))
            .expect("watched")
    }
    fn counts(&mut self, counts: bool) -> Value {
        let input = json!({"script": NAME, "counts": counts});
        self.ask("trade.lock.script.count", input).expect("counts")
    }
    fn set_from(&mut self, value: Value) -> Said {
        let input = json!({"script": NAME, "values": {"From": value}});
        self.ask("trade.lock.script.inputs.set", input)
    }
    fn lock(&mut self) -> Value {
        self.ask("trade.lock.script.answers", json!({}))
            .expect("reads")["locks"][0]
            .clone()
    }
    fn values(&mut self) -> Vec<String> {
        let lock = self.lock();
        let inputs = lock["inputs"].as_array().expect("inputs");
        (inputs.iter())
            .map(|input| input["value"]["value"].as_str().unwrap_or("?").to_owned())
            .collect()
    }
    fn kept(&self) -> String {
        std::fs::read_to_string(self.home.join(FILE)).unwrap_or_default()
    }
    /// Answers after `after`, once none came for a while.
    fn answers_after(&mut self, after: u64) -> Vec<Value> {
        for _ in 0..100 {
            self.host.desk.runtime.drain_tabs(&test_config());
            std::thread::sleep(Duration::from_millis(10));
        }
        let input = json!({ "after": after.to_string() });
        let read = self.ask("trade.lock.script.answers", input);
        read.expect("reads")["answers"]
            .as_array()
            .expect("a list")
            .clone()
    }
}

fn text(value: &str) -> Value {
    json!({"type": "str", "value": value})
}

#[test]
fn probe_the_api_says_how_a_lock_counts() {
    let _healthy = healthy();
    let mut log = Log::default();
    let mut app = app_in(ScratchDir::new("time-probe"));
    say(&format!(
        "index: {}",
        app.ask("script.api", json!({})).expect("index")
    ));
    let api = app
        .ask("script.api", json!({"kind": "lock"}))
        .expect("lock");
    say(&format!("kinds: {}", api["kinds"]));
    for step in api["steps"].as_array().expect("steps") {
        say(&format!("step: {step}"));
    }
    let steps = api["steps"].to_string();
    for word in [
        "trade.lock.script.count",
        "waits_until_next_session",
        "a demo or real order never waits",
        "09:30",
    ] {
        log.check(steps.contains(word), &format!("steps name {word}"));
    }
    let contract = api["contract"].as_str().expect("text");
    for word in [
        "time(title: string",
        "order_stop",
        "positionResult",
        "ask.clock",
    ] {
        log.check(contract.contains(word), &format!("contract has {word}"));
    }
    let indicator = app
        .ask("script.api", json!({"kind": "indicator"}))
        .expect("indicator");
    let contract = indicator["contract"].as_str().expect("text");
    log.check(
        contract.contains("time(title: string"),
        "an indicator's contract has it",
    );
    for line in contract.lines().filter(|line| line.contains("ask.")) {
        say(&format!("an indicator's contract names ask: {line}"));
    }
}

#[test]
fn probe_defaults() {
    let _healthy = healthy();
    let mut log = Log::default();
    let mut app = app_in(ScratchDir::new("time-probe"));
    let cases = [
        (r#""12:00""#, true),
        (r#""00:00""#, true),
        (r#""23:59""#, true),
        (r#""9:30""#, false),
        (r#""noon""#, false),
        (r#""25:00""#, false),
        (r#""24:00""#, false),
        (r#""2000:00""#, false),
        (r#""""#, false),
        (r#""09:30\n""#, false),
        ("930", false),
        ("true", false),
        ("undefined", false),
        ("null", false),
    ];
    for (default, good) in cases {
        let lock = format!(
            "lock(\"D\", {{}}, (ask) => ({{ warn: `${{typeof from}} ${{from}}` }}));\nconst from = input.time(\"From\", {default});\n"
        );
        let bars = format!(
            "indicator(\"D\");\nconst from = input.time(\"From\", {default});\nplot(Number(from.slice(0, 2)), \"p\");\n"
        );
        for (kind, source) in [("lock", &lock), ("indicator", &bars)] {
            let read = app.ask("script.check", json!({ "source": source }));
            let read = read.unwrap_or_else(|(why, _)| json!({"refused": why}));
            let brief = json!([read["ok"], read["errors"], read["inputs"], read["refused"]]);
            let as_meant = if good {
                read["ok"] == json!(true)
            } else {
                read["ok"] != json!(true) && read.to_string().contains("such as")
            };
            log.check(as_meant, &format!("{kind} default {default}: {brief}"));
        }
        let saved = app.ask(
            "script.save",
            json!({"name": "d.js", "source": lock, "role": "lock", "replace": true}),
        );
        log.check(
            saved.is_ok() == good,
            &format!("save, default {default}: {saved:?}"),
        );
    }
    for call in [
        r#"input.time("From", "12:00", { min: "09:00" })"#,
        r#"input.time("12:00")"#,
        r#"input.time("From")"#,
        r#"input.hour("From", "12:00")"#,
    ] {
        let source = format!("lock(\"D\", {{}}, () => {{}});\nconst from = {call};\n");
        let read = app.ask("script.check", json!({ "source": source }));
        let read = read.unwrap_or_else(|(why, _)| json!({"errors": why}));
        say(&format!("{call}: ok {} {}", read["ok"], read["errors"]));
    }
}

#[test]
fn probe_a_time_is_set_read_compared_and_kept() {
    let _healthy = healthy();
    let mut log = Log::default();
    let mut app = app_in(ScratchDir::new("time-probe"));
    let watched = app.save_and_watch(LUNCH);
    say(&format!("watched: {watched}"));
    app.at(0, 9, 0);
    for counting in [false, true] {
        say(&format!("count {counting}: {}", app.counts(counting)));
        let (values, kept, events) = (app.values(), app.kept(), app.host.journal.len());
        let refused = [
            text("noon"),
            text("9:30"),
            text("25:00"),
            text("2000:00"),
            text(""),
            text("24:00"),
            text("09:60"),
            text(" 09:30"),
            text("09:30 "),
            text("+9:30"),
            text("0930"),
            text("09:30:00"),
            text("١٢:٠٠"),
            json!({"type": "int", "value": 930}),
            json!({"type": "float", "value": "9.5"}),
            json!({"type": "bool", "value": true}),
        ];
        for value in refused {
            let why = app.set_from(value.clone());
            let named =
                matches!(&why, Err((why, false)) if why.contains("09:30") && why.contains("From"));
            log.check(named, &format!("set {value}: {why:?}"));
            let same = app.values() == values && app.kept() == kept;
            log.check(same && app.host.journal.len() == events, "nothing changed");
        }
        for value in [
            json!("09:30"),
            json!(930),
            json!(true),
            json!(null),
            json!({"type": "time", "value": "09:30"}),
            json!({"type": "string", "value": "09:30"}),
        ] {
            let why = app.set_from(value.clone());
            log.check(why.is_err(), &format!("untyped {value}: {why:?}"));
            log.check(
                app.values() == values && app.kept() == kept,
                "nothing changed",
            );
        }
        // One good and one bad in the same call.
        let input =
            json!({"script": NAME, "values": {"From": text("09:30"), "Until": text("9:45")}});
        let why = app.ask("trade.lock.script.inputs.set", input);
        log.check(
            why.is_err() && app.values() == values,
            &format!("half good: {why:?}"),
        );
    }
    for good in ["00:00", "23:59", "09:30"] {
        let set = app.set_from(text(good));
        log.check(set.is_ok(), &format!("set {good}: {set:?}"));
        log.check(app.values() == [good, "13:00"], "read back");
    }
    app.restart();
    log.check(app.values() == ["09:30", "13:00"], "kept over a restart");
    for (hour, minute, refuses) in [
        (9, 29, false),
        (9, 30, true),
        (10, 0, true),
        (12, 59, true),
        (13, 0, false),
    ] {
        app.at(0, hour, minute);
        let told = app.probe();
        log.check(
            told.refused == refuses,
            &format!("{hour}:{minute}: {told:?}"),
        );
    }
    // Once the day has a trade the change waits.
    app.at(0, 13, 5);
    log.check(!app.market(Side::Buy, 1).refused, "a trade");
    app.close_one(10);
    let input = json!({"script": NAME, "values": {"From": text("13:06"), "Until": text("13:30")}});
    let set = app.ask("trade.lock.script.inputs.set", input).expect("set");
    log.check(
        set["waits_until_next_session"] == json!(true),
        &format!("waits: {set}"),
    );
    let why = app.set_from(text("noon"));
    log.check(why.is_err(), &format!("bad while one waits: {why:?}"));
    app.at(0, 13, 10);
    let told = app.probe();
    log.check(
        !told.refused,
        &format!("the old time holds today: {told:?}"),
    );
    app.restart();
    let told = app.probe();
    log.check(!told.refused, &format!("also after a restart: {told:?}"));
    say(&format!("lock while it waits: {}", app.lock()));
    let off = app.counts(false);
    log.check(
        off["waits_until_next_session"] == json!(true),
        &format!("an end waits: {off}"),
    );
    app.counts(true);
    for (minute, refuses) in [(5, false), (6, true), (30, false)] {
        app.at(1, 13, minute);
        let told = app.probe();
        log.check(
            told.refused == refuses,
            &format!("next day 13:{minute}: {told:?}"),
        );
    }
}

#[test]
fn probe_demo_and_real_are_never_held_back() {
    let _healthy = healthy();
    let mut log = Log::default();
    for (mode, route) in [(TradeMode::Demo, "demo"), (TradeMode::Real, "real")] {
        let mut app = app_in(ScratchDir::new("time-probe"));
        app.save_and_watch("lock(\"No\", {}, (ask) => ({ refuse: `no at ${ask.clock}` }));");
        app.at(0, 9, 0);
        let told = app.market(Side::Buy, 1);
        log.check(!told.refused, &format!("only watched: {told:?}"));
        app.close_one(5);
        app.counts(true);
        let told = app.market(Side::Buy, 1);
        log.check(told.refused, &format!("simulator, counting: {told:?}"));
        let (venue, script) = broker(mode);
        app.account().attach_broker(venue);
        app.print(PRICE);
        let before = std::cell::RefCell::borrow(&script).submits;
        let told = app.market(Side::Buy, 1);
        log.check(!told.refused, &format!("{route}: {told:?}"));
        let sent = std::cell::RefCell::borrow(&script).submits - before;
        log.check(sent == 1, &format!("{route}: {sent} reached the broker"));
        let answers = app.answers_after(0);
        for answer in &answers {
            say(&format!(
                "{} order {} answer {}",
                answer["route"], answer["order"], answer["answer"]
            ));
        }
        let last = answers.last().expect("asked");
        log.check(
            last["route"] == json!(route) && last["order"] == json!(null),
            &format!("{route}: it touched no order"),
        );
    }
}

#[test]
fn probe_a_part_closed_at_a_loss() {
    let _healthy = healthy();
    let mut log = Log::default();
    let mut app = app_in(ScratchDir::new("time-probe"));
    app.save_and_watch(
        r#"lock("Parts", {}, (ask) => {
  if (ask.kind !== "entry") return;
  const day = ask.day;
  if (day.unknown) return { warn: "day " + day.unknown };
  if (day.closes.unknown) return { warn: "closes " + day.closes.unknown };
  const held = ask.position.unknown ? "?" : ask.position.quantity;
  return { warn: `held ${held}; ` + day.closes.map((c) => `${c.result}/${c.dayResult}/${c.positionResult}`).join(" ") };
});"#,
    );
    app.counts(true);
    app.at(0, 9, 0);
    app.market(Side::Buy, 3);
    let mut expect = |app: &mut App, end: &str| {
        let told = app.probe();
        log.check(told.said.contains(end), &format!("want {end}: {told:?}"));
    };
    app.close_one(-100);
    expect(&mut app, "held 2; -100/-100/-100");
    app.close_one(250);
    expect(&mut app, "held 1; -100/-100/-100 250/150/150");
    app.close_one(-20);
    expect(&mut app, "held 0; -100/-100/-100 250/150/150 -20/130/130");
    app.print(PRICE);
    app.market(Side::Buy, 2);
    expect(&mut app, "held 2; -100/-100/-100 250/150/150 -20/130/130");
    app.close_one(-7);
    expect(&mut app, "-20/130/130 -7/123/-7");
}

fn order_stops(account: &mut PaperAccount, stop: Option<i64>) -> String {
    let id = resting(account).expect("it rests").id;
    let stop = stop.map(|away| Decimal::from(PRICE - away));
    let set = account.set_order_bracket(id, Bracket::whole(stop, None));
    set.map_or_else(|why| format!("refused: {why:?}"), |_| "went".to_owned())
}

fn limit(account: &mut PaperAccount, away: i64, stop: Option<i64>, quantity: i64) -> String {
    let stop = stop.map(|away| Decimal::from(PRICE - away));
    let order = OrderIntent::limit(
        Side::Buy,
        Decimal::from(quantity),
        Decimal::from(PRICE - away),
    )
    .with_bracket(Bracket::whole(stop, None));
    match account.try_place_intent(order) {
        Ok(_) => "went".to_owned(),
        Err(why) => format!("refused: {why:?}"),
    }
}

#[test]
fn probe_what_an_order_stop_is() {
    let _healthy = healthy();
    let mut log = Log::default();
    let mut app = app_in(ScratchDir::new("time-probe"));
    app.save_and_watch("lock(\"Says\", {}, (ask) => ({ warn: ask.kind }));");
    app.at(0, 9, 0);
    type Act = fn(&mut PaperAccount) -> String;
    let steps: [(&str, Act, &[&str]); 14] = [
        (
            "a limit with a stop",
            |a| limit(a, 1_000, Some(1_200), 1),
            &["entry"],
        ),
        (
            "its stop farther",
            |a| order_stops(a, Some(1_300)),
            &["order_stop"],
        ),
        ("its stop closer", |a| order_stops(a, Some(1_100)), &[]),
        (
            "its price",
            |a| {
                let id = resting(a).expect("rests").id;
                format!(
                    "{} events",
                    a.amend_order_price(id, Decimal::from(PRICE - 900)).len()
                )
            },
            &["reprice"],
        ),
        ("its stop off", |a| order_stops(a, None), &["order_stop"]),
        ("a first stop, flat", |a| order_stops(a, Some(5_000)), &[]),
        (
            "cancel",
            |a| {
                a.cancel_all_orders();
                String::new()
            },
            &[],
        ),
        (
            "a market buy",
            |a| {
                let one = OrderIntent::market(Side::Buy, Decimal::ONE);
                format!("{}", a.try_place_intent(one).is_ok())
            },
            &["entry"],
        ),
        (
            "the position's first stop",
            |a| {
                stop_position(a, Some(500));
                String::new()
            },
            &[],
        ),
        (
            "the position's stop farther",
            |a| {
                stop_position(a, Some(800));
                String::new()
            },
            &["position_stop"],
        ),
        (
            "a limit without a stop",
            |a| limit(a, 100, None, 1),
            &["entry"],
        ),
        (
            "its first stop, farther than the position's",
            |a| order_stops(a, Some(2_000)),
            &["order_stop"],
        ),
        (
            "another limit without a stop",
            |a| {
                a.cancel_all_orders();
                stop_position(a, Some(800));
                limit(a, 100, None, 1)
            },
            &["entry"],
        ),
        (
            "its first stop, closer than the position's",
            |a| order_stops(a, Some(300)),
            &[],
        ),
    ];
    let mut after = 0;
    for (name, act, want) in steps {
        let came = act(app.account());
        app.print(PRICE);
        let answers = app.answers_after(after);
        if let Some(last) = answers.last() {
            after = last["sequence"]
                .as_str()
                .expect("text")
                .parse()
                .expect("a number");
        }
        let kinds: Vec<_> = (answers.iter())
            .map(|answer| answer["answer"]["reason"].as_str().unwrap_or("?"))
            .collect();
        let stops: Vec<_> = answers
            .iter()
            .map(|answer| &answer["question"]["stops"])
            .collect();
        log.check(
            kinds == want,
            &format!("{name} ({came}): want {want:?}, asked {kinds:?} {stops:?}"),
        );
    }
    // "these cannot be trimmed"
    let source = "lock(\"Trims\", {}, (ask) => { if (ask.kind === \"order_stop\") return { trim: 1, reason: \"less\" }; });";
    let input = json!({"name": "trims.js", "source": source, "role": "lock"});
    let saved = app.ask("script.save", input);
    log.check(
        saved.is_err(),
        &format!("a trim of an order's stop: {saved:?}"),
    );
}

#[test]
fn probe_a_list_saved_with_texts() {
    let _healthy = healthy();
    let mut log = Log::default();
    let old = LUNCH.replace("input.time(", "input.string(");
    let mut app = app_in(ScratchDir::new("time-probe"));
    app.save_and_watch(&old);
    let input = json!({"script": NAME, "values": {"From": text("9:30"), "Until": text("13:45")}});
    let set = app.ask("trade.lock.script.inputs.set", input);
    log.check(
        set.is_ok(),
        &format!("a text input still takes any text: {set:?}"),
    );
    app.at(0, 9, 0);
    app.counts(true);
    say(&format!("file:\n{}", app.kept()));
    app.restart();
    log.check(
        app.values() == ["9:30", "13:45"],
        "the old list reads as it was",
    );
    let App { home, host, .. } = app;
    drop(host);

    // The same list, its text now asking for times.
    let path = home.join(FILE);
    let list = std::fs::read_to_string(&path).expect("kept");
    let edited = list.replace("input.string(", "input.time(");
    assert_ne!(list, edited);
    std::fs::write(&path, edited).expect("written");
    let mut app = app_in(home);
    let values = app.values();
    log.check(
        values == ["12:00", "13:45"],
        &format!("bound to times: {values:?}"),
    );
    for (hour, minute, refuses) in [
        (11, 59, false),
        (12, 0, true),
        (13, 44, true),
        (13, 45, false),
    ] {
        app.at(0, hour, minute);
        let told = app.probe();
        log.check(
            told.refused == refuses,
            &format!("{hour}:{minute}: {told:?}"),
        );
    }

    // The way a person gets there: the edited text saved, then watched again.
    let mut app = app_in(ScratchDir::new("time-probe"));
    app.save_and_watch(&old);
    let input = json!({"script": NAME, "values": {"From": text("9:30"), "Until": text("13:45")}});
    app.ask("trade.lock.script.inputs.set", input).expect("set");
    let watched = app.save_and_watch(LUNCH);
    say(&format!("watched again with times: {watched}"));
    let values = app.values();
    say(&format!("INFO after a new watch (13:45 kept?): {values:?}"));
}
