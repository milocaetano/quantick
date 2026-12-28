//! Throwaway, not to be merged: the inputs of a lock script as somebody who only
//! has the named calls sees them. Each probe writes down what came out and fails
//! at its end with every answer that was not the one expected.

use std::io::Write as _;

use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::report::SessionSource;
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::watched_locks::FILE;
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::lock_calls_tests::Host;
use super::*;

const START_MS: i64 = 1_798_460_000_000;
const DAY_MS: i64 = 86_400_000;
const FIRST: &str = "TESTUSDT";
const SECOND: &str = "ETHUSDT";

struct Probe {
    host: Host,
    home: ScratchDir,
    name: &'static str,
    at: u64,
    day: i64,
    bad: Vec<String>,
}

fn float(value: &str) -> Value {
    json!({ "type": "float", "value": value })
}

fn int(value: i64) -> Value {
    json!({ "type": "int", "value": value })
}

/// A lock that refuses everything and says the value of each named input.
fn says(inputs: &str, names: &str) -> String {
    format!("lock(\"Echo\", {{}}, () => ({{ refuse: [{names}].join(\"/\") }}));\n{inputs}\n")
}

impl Probe {
    fn new(name: &'static str) -> Self {
        let home = ScratchDir::new(name);
        crate::metrics::pin_wall_clock(Some(START_MS));
        let host = Host::open(&home);
        let mut probe = Self {
            host,
            home,
            name,
            at: 0,
            day: 0,
            bad: Vec::new(),
        };
        probe.print(0);
        probe
    }

    fn note(&self, what: &str) {
        // Past the capture of a passing test.
        let _ = writeln!(std::io::stderr(), "PROBE {}: {what}", self.name);
    }

    fn is(&mut self, what: &str, got: &Value, want: Value) {
        self.note(&format!("{what} -> {got}"));
        if *got != want {
            self.bad.push(format!("{what}: got {got}, expected {want}"));
        }
    }

    fn has(&mut self, what: &str, got: &str, want: &str) {
        self.note(&format!("{what} -> {got}"));
        if !got.contains(want) {
            self.bad
                .push(format!("{what}: got {got:?}, expected {want:?} in it"));
        }
    }

    fn done(self) {
        assert!(self.bad.is_empty(), "\n{}", self.bad.join("\n"));
    }

    fn call(&mut self, call: &str, input: Value) -> Result<Value, String> {
        let id = format!("trade.lock.script.{call}");
        self.host.invoke(&id, &input).map_err(|(why, _)| why)
    }

    /// Write the text to the library and watch it.
    fn watch(&mut self, text: &str) -> Value {
        self.home.write("library/a.js", text);
        let watched = self.call("watch", json!({ "script": "a.js" }));
        watched.unwrap_or_else(|why| panic!("{}: {why}", self.name))
    }

    fn set(&mut self, asset: Option<&str>, values: Value) -> Result<Value, String> {
        let mut input = json!({ "script": "a.js", "values": values });
        if let Some(asset) = asset {
            input["asset"] = json!(asset);
        }
        self.call("inputs.set", input)
    }

    fn sets(&mut self, asset: Option<&str>, values: Value) -> Value {
        let set = self.set(asset, values);
        set.unwrap_or_else(|why| panic!("{}: {why}", self.name))
    }

    fn count(&mut self) {
        let counted = self.call("count", json!({ "script": "a.js", "counts": true }));
        counted.unwrap_or_else(|why| panic!("{}: {why}", self.name));
    }

    fn locks(&mut self) -> Value {
        self.call("answers", json!({})).expect("reads")["locks"].clone()
    }

    fn account(&mut self, tab: usize) -> &mut PaperAccount {
        let tab = self.host.desk.runtime.tabs.runtime_mut(tab);
        tab.paper.account_mut().borrow_mut()
    }

    /// One print to `tab`, and a drain of every tab.
    fn print(&mut self, tab: usize) {
        self.at += 1;
        let at = i64::try_from(self.at).expect("small");
        let now = START_MS + self.day * DAY_MS + at * 500;
        crate::metrics::pin_wall_clock(Some(now));
        let print = quantick_engine::Trade {
            timestamp_ms: now,
            price: Decimal::from(100),
            ..quantick_session::tab::test_support::trade(self.at)
        };
        let tab = self.host.desk.runtime.tabs.runtime_mut(tab);
        tab.port.events.push_back(FeedEvent::LiveBatch(vec![print]));
        self.host.desk.runtime.drain_tabs(&test_config());
    }

    /// A chart of the second asset, live or playing a recording.
    fn second(&mut self, source: SessionSource) {
        let desk = &mut self.host.desk;
        let plan = desk.runtime.tabs.plan_open();
        let now = Now {
            at: Instant::now(),
            wall_ms: 0,
        };
        let (feed, symbol, port) = ("binance".into(), SECOND.into(), FakePort::default());
        let dir = desk.dir.join("second");
        let mut tab: TestTab = Tab::new(40, feed, symbol, TICK.of(50), port, dir, now);
        (tab.time_panes).extend([1, 2].map(|n| TestPane::time(40 + n, 60_000)));
        tab.set_layout(CanvasLayout::TimeTimeAndFlow);
        let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
        account.set_session_source(source);
        desk.runtime.tabs.append(plan, tab);
        self.print(1);
        let asset = self.account(1).lock_at().asset.to_owned();
        assert_eq!(asset, SECOND);
    }

    fn restart(&mut self) {
        let (host, home) = (&mut self.host, &self.home);
        host.restart(home);
        self.print(0);
    }

    /// Buy one on `tab`: the refusal's sentence, or `sent`.
    fn buy(&mut self, tab: usize) -> String {
        self.print(tab);
        let one = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
        let answer = match self.account(tab).try_place_intent(one) {
            Ok(_) => "sent".to_owned(),
            Err(EntryRefusal::Lock(why)) => why.sentence,
            Err(other) => panic!("{other:?}"),
        };
        self.print(tab);
        answer
    }

    fn close(&mut self, tab: usize) {
        let _ = self.account(tab).close_position();
        self.print(tab);
        assert!(self.account(tab).position_summary().is_none());
    }

    /// The common value of each input and those of its assets, by name.
    fn values(lock: &Value) -> Value {
        let inputs = lock["inputs"].as_array().expect("a list").iter();
        inputs
            .map(|input| {
                let own = input["assets"].as_object().map(|own| {
                    let own = own.iter();
                    own.map(|(asset, value)| (asset.clone(), value["value"].clone()))
                        .collect::<serde_json::Map<_, _>>()
                });
                json!([input["name"], input["value"]["value"], own])
            })
            .collect()
    }
}

#[test]
fn labels_places_and_limits_change_around_kept_keys() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-edits");
    p.second(SessionSource::Live);
    let v1 = says(
        r#"const most = input.float("Most points", 5, { key: "most", unit: "pts", looser: "up", perAsset: true });
const from = input.time("From", "09:00", { key: "from", looser: "down" });
const few = input.int("Few", 1, { key: "few", max: 10 });
const word = input.string("Word", "a", { key: "word", hint: "Any word." });
const on = input.bool("On", false, { key: "on", looser: "down" });"#,
        "most, from, few, word, on",
    );
    let first = p.watch(&v1);
    p.note(&format!("the first answer in full: {first}"));
    p.sets(
        None,
        json!({
            "most": float("7.5"), "from": { "type": "str", "value": "10:30" }, "few": int(9),
            "word": { "type": "str", "value": "zé, \"b\"" }, "on": { "type": "bool", "value": true },
        }),
    );
    p.sets(Some(SECOND), json!({ "most": float("8") }));

    // The file moved everything, renamed the labels, added one in front.
    let v2 = says(
        r#"const extra = input.int("Few", 3, { key: "extra" });
const on = input.bool("Switched on", false, { key: "on" });
const word = input.string("Text", "b", { key: "word" });
const few = input.int("Fewest", 2, { key: "few", max: 10 });
const from = input.time("Not before", "08:00", { key: "from" });
const most = input.float("Farthest", 6, { key: "most", perAsset: true });"#,
        "extra, on, word, few, from, most",
    );
    let again = p.watch(&v2);
    p.is(
        "all kept by key, a label taken over by a new input takes nothing",
        &Probe::values(&again),
        json!([
            ["extra", 3, null],
            ["on", true, null],
            ["word", "zé, \"b\"", null],
            ["few", 9, null],
            ["from", "10:30", null],
            ["most", "7.5", { "ETHUSDT": "8" }]
        ]),
    );
    p.is("nothing dropped", &again["inputs_dropped"], Value::Null);
    p.count();
    let (one, two) = (p.buy(0), p.buy(1));
    p.has(
        "asked on the first chart",
        &one,
        "3/true/zé, \"b\"/9/10:30/7.5",
    );
    p.has(
        "asked on the second chart",
        &two,
        "3/true/zé, \"b\"/9/10:30/8",
    );

    // Kinds, limits and perAsset change under the same keys.
    let v3 = says(
        r#"const most = input.float("Farthest", 6, { key: "most", min: 7.9, max: 100, step: 0.1 });"#
            .replace("6,", "10,")
            .as_str(),
        "most",
    );
    let v3 = format!(
        "{v3}{}",
        r#"const few = input.float("Fewest", 2, { key: "few" });
const word = input.time("Text", "08:00", { key: "word" });
const from = input.string("Not before", "x", { key: "from" });"#
    );
    let third = p.watch(&v3);
    p.is(
        "values that no longer fit are at the default",
        &Probe::values(&third),
        json!([
            ["most", "10", null],
            ["few", "2", null],
            ["word", "08:00", null],
            ["from", "10:30", null]
        ]),
    );
    let dropped = third["inputs_dropped"].to_string();
    for name in [
        "most = 7.5",
        "most for ETHUSDT = 8",
        "few = 9",
        "word = zé",
        "on = true",
    ] {
        p.has("each dropped value is said", &dropped, name);
    }

    // A text with a fault takes nothing away.
    p.sets(None, json!({ "most": float("20") }));
    p.home.write(
        "library/a.js",
        "lock('x', {}, () => {}); input.int('n', 1, { key: 'n', key2: 1 });",
    );
    let fault = p.call("watch", json!({ "script": "a.js" }));
    p.has("an unknown option", &fault.expect_err("a fault"), "key2");
    let locks = p.locks();
    p.is(
        "still the old text's values",
        &Probe::values(&locks[0])[0],
        json!(["most", "20", null]),
    );
    p.is(
        "the file is seen as edited",
        &locks[0]["file"],
        json!("edited"),
    );
    p.restart();
    let locks = p.locks();
    p.is(
        "also after a restart",
        &Probe::values(&locks[0])[0],
        json!(["most", "20", null]),
    );
    let same = p.watch(&v3);
    p.is(
        "and once the file is right again",
        &Probe::values(&same)[0],
        json!(["most", "20", null]),
    );
    p.done();
}

#[test]
fn a_first_key_and_a_label_alone() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-first-key");
    p.second(SessionSource::Live);
    let v1 = says(
        r#"const most = input.float("Most points", 5, { perAsset: true });
const few = input.int("Few", 1);"#,
        "most, few",
    );
    p.watch(&v1);
    p.sets(None, json!({ "Most points": float("50"), "Few": int(4) }));
    p.sets(Some(SECOND), json!({ "Most points": float("60") }));
    let keyed = v1
        .replace("{ perAsset", "{ key: \"most\", perAsset")
        .replace("\"Few\", 1", "\"Few\", 1, { key: \"few\" }");
    let kept = p.watch(&keyed);
    p.is(
        "a first key under the same label keeps the values",
        &Probe::values(&kept),
        json!([["most", "50", { "ETHUSDT": "60" }], ["few", 4, null]]),
    );
    p.is("nothing dropped", &kept["inputs_dropped"], Value::Null);
    let moved = keyed.replace("\"Most points\"", "\"Farthest\"");
    let kept = p.watch(&moved);
    p.is(
        "the label may change after that",
        &Probe::values(&kept)[0],
        json!(["most", "50", { "ETHUSDT": "60" }]),
    );
    let by_label = p.set(None, json!({ "Farthest": float("1") }));
    p.has(
        "set by label where there is a key",
        &by_label.expect_err("no such name"),
        "it has most; few",
    );
    // The key goes again: the name is the label now.
    let bare = moved.replace("key: \"most\", ", "");
    let kept = p.watch(&bare);
    p.has(
        "a key taken away",
        &kept["inputs_dropped"].to_string(),
        "most = 50",
    );
    p.sets(None, json!({ "Farthest": float("70") }));
    // No key, another label: today's rule, the label is the name.
    let kept = p.watch(&bare.replace("\"Farthest\"", "\"Widest\""));
    p.has(
        "another label without a key",
        &kept["inputs_dropped"].to_string(),
        "Farthest = 70",
    );
    p.done();
}

/// The key's own value, against that of an input whose old label is its label now.
fn taken_label(name: &'static str, cap_first: bool) {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new(name);
    let cap = "const cap = input.float(\"Cap\", 10, { key: \"cap\" });";
    let limit = "const limit = input.float(\"Limit\", 20);";
    let both = if cap_first {
        [cap, limit]
    } else {
        [limit, cap]
    };
    p.watch(&says(&both.join("\n"), "cap"));
    p.sets(None, json!({ "cap": float("70"), "Limit": float("50") }));
    let new = p.watch(&says(
        "const cap = input.float(\"Limit\", 10, { key: \"cap\" });",
        "cap",
    ));
    p.is(
        "the value kept under the key itself wins",
        &Probe::values(&new),
        json!([["cap", "70", null]]),
    );
    p.has(
        "the other one is said",
        &new["inputs_dropped"].to_string(),
        "Limit = 50",
    );
    p.done();
}

#[test]
fn a_label_taken_over_keyed_one_first() {
    taken_label("probe-label-a", true);
}

#[test]
fn a_label_taken_over_keyed_one_last() {
    taken_label("probe-label-b", false);
}

#[test]
fn a_value_set_stays_when_the_default_passes_through_it() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-default");
    let text = |default: i64| {
        says(
            &format!(
                "const most = input.int(\"Most\", {default}, {{ key: \"most\", looser: \"up\" }});"
            ),
            "most",
        )
    };
    p.watch(&text(40));
    let never = p.watch(&text(45));
    p.is(
        "a value never set follows the default",
        &Probe::values(&never)[0][1],
        json!(45),
    );
    p.sets(None, json!({ "most": int(50) }));
    let same = p.watch(&text(50));
    p.is(
        "the text takes the set value as its default",
        &Probe::values(&same)[0][1],
        json!(50),
    );
    let later = p.watch(&text(90));
    p.note(&format!("dropped: {}", later["inputs_dropped"]));
    p.is(
        "the value set by hand stays",
        &Probe::values(&later)[0][1],
        json!(50),
    );
    p.done();
}

#[test]
fn a_list_from_before_the_names_keeps_its_values() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-old-list");
    let old = says(
        "const a = input.int(\"First\", 1);\nconst b = input.float(\"Second\", 2);\nconst c = input.int(\"Third\", 3);",
        "a, b, c",
    );
    p.watch(&old);
    p.sets(None, json!({ "First": int(11), "Second": float("22") }));
    p.count();
    let path = p.home.join(FILE);
    let text = std::fs::read_to_string(&path).expect("kept");
    let from = text.find("names = [").expect("it has names");
    let to = from + text[from..].find(']').expect("a list") + 1;
    let unnamed = format!("{}{}", &text[..from], text[to..].trim_start());
    let unnamed = match unnamed.find("unset = [") {
        Some(from) => {
            let to = from + unnamed[from..].find(']').expect("a list") + 1;
            format!("{}{}", &unnamed[..from], unnamed[to..].trim_start())
        }
        None => unnamed,
    };
    std::fs::write(&path, &unnamed).expect("writes");
    p.note(&format!("the old list:\n{unnamed}"));
    p.restart();
    let locks = p.locks();
    p.is(
        "read by place",
        &Probe::values(&locks[0]),
        json!([
            ["First", 11, null],
            ["Second", "22", null],
            ["Third", 3, null]
        ]),
    );
    p.is(
        "nothing waits",
        &locks[0]["waits_until_next_session"],
        json!(false),
    );
    let said = p.buy(0);
    p.has("and asked with them", &said, "11/22/3");
    let new = p.watch(&says(
        "const c = input.int(\"Third\", 30, { key: \"c\" });\nconst b = input.float(\"Second\", 2, { key: \"b\" });\nconst a = input.int(\"First\", 1);",
        "a, b, c",
    ));
    p.is(
        "then edited, moved and given keys",
        &Probe::values(&new),
        json!([["c", 30, null], ["b", "22", null], ["First", 11, null]]),
    );
    p.restart();
    let said = p.buy(0);
    p.has("also after one more restart", &said, "11/22/30");
    p.done();
}

/// Two charts, two assets, on a quiet day, a traded one, and across a restart.
fn two_charts(name: &'static str, source: SessionSource) {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new(name);
    let text = r#"lock("Echo", {}, (ask) => {
  if (Number(ask.quantity) > most) return { refuse: `most ${most} on ${ask.symbol}` };
});
const most = input.int("Most", 1, { key: "most", min: 0, max: 9, looser: "up", perAsset: true });"#;
    p.watch(text);
    p.count();
    let early = p.set(Some(SECOND), json!({ "most": int(0) }));
    p.has(
        "before any chart of it",
        &early.expect_err("not known"),
        FIRST,
    );
    p.second(source);
    for (asset, why) in [("ethusdt", SECOND), ("", FIRST), ("ETHUSDT ", SECOND)] {
        let refused = p.set(Some(asset), json!({ "most": int(0) }));
        p.has(
            &format!("asset {asset:?}"),
            &refused.expect_err("not known"),
            why,
        );
    }
    let refused = p.set(Some(SECOND), json!({ "most": int(10) }));
    p.has("over the limit", &refused.expect_err("max 9"), "9");
    let own = p.sets(Some(SECOND), json!({ "most": int(0) }));
    p.is(
        "one of its own",
        &Probe::values(&own)[0],
        json!(["most", 1, { "ETHUSDT": 0 }]),
    );
    let refused = p.buy(1);
    p.has("the second goes by its own", &refused, "most 0 on ETHUSDT");
    // The first trades: from now on a change waits.
    let sent = p.buy(0);
    p.has("the first by the common one", &sent, "sent");
    p.close(0);
    let set = p.sets(None, json!({ "most": int(0) }));
    p.is(
        "the common one waits",
        &set["waits_until_next_session"],
        json!(true),
    );
    let set = p.sets(Some(SECOND), json!({ "most": int(3) }));
    p.is(
        "so does the asset's",
        &set["waits_until_next_session"],
        json!(true),
    );
    for restarted in [false, true] {
        if restarted {
            p.restart();
            p.second(source);
        }
        let what = if restarted { "restarted: " } else { "" };
        let locks = p.locks();
        p.is(
            &format!("{what}wanted"),
            &Probe::values(&locks[0])[0],
            json!(["most", 0, { "ETHUSDT": 3 }]),
        );
        p.is(
            &format!("{what}waits"),
            &locks[0]["waits_until_next_session"],
            json!(true),
        );
        let sent = p.buy(0);
        p.has(&format!("{what}the first today"), &sent, "sent");
        p.close(0);
        let said = p.buy(1);
        // A recording goes by the live day's list or by the wanted one.
        p.note(&format!("{what}the second today -> {said}"));
        if source == SessionSource::Live {
            p.has(
                &format!("{what}the second today"),
                &said,
                "most 0 on ETHUSDT",
            );
        }
        if said == "sent" {
            p.close(1);
        }
    }
    p.day = 1;
    p.print(0);
    p.print(1);
    let (first, second) = (p.buy(0), p.buy(1));
    p.has("the next day, the first", &first, "most 0 on TESTUSDT");
    p.has("the next day, the second", &second, "sent");
    p.close(1);
    p.restart();
    p.second(source);
    let (first, second) = (p.buy(0), p.buy(1));
    p.has("restarted there, the first", &first, "most 0 on TESTUSDT");
    p.has("restarted there, the second", &second, "sent");
    p.close(1);
    let kept = std::fs::read_to_string(p.home.join(quantick_stores::lock_decisions::FILE));
    let kept = kept.expect("decisions are kept");
    p.has("what was asked with is kept", &kept, "\"most\":3");
    p.done();
}

#[test]
fn two_live_charts_keep_their_own_values() {
    two_charts("probe-two-live", SessionSource::Live);
}

#[test]
fn a_live_chart_and_a_recording_keep_their_own_values() {
    two_charts("probe-two-recorded", SessionSource::Replay);
}

#[test]
#[allow(clippy::explicit_counter_loop)]
fn a_watched_lock_answers_each_chart_and_null_takes_a_value_back() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-watched");
    p.second(SessionSource::Replay);
    p.watch(&says(
        "const most = input.float(\"Most\", 5, { key: \"most\", perAsset: true });\nconst b = input.int(\"B\", 1, { key: \"b\" });",
        "most, b",
    ));
    p.sets(Some(SECOND), json!({ "most": float("0.25") }));
    let mut seen = 0;
    for (tab, want) in [(1, "0.25/1"), (0, "5/1"), (1, "0.25/1")] {
        let sent = p.buy(tab);
        p.has("only watched, the order goes", &sent, "sent");
        let deadline = Instant::now() + Duration::from_secs(60);
        let said = loop {
            p.print(0);
            let read = p
                .call("answers", json!({ "after": seen.to_string() }))
                .expect("reads");
            if let Some(answer) = read["answers"].get(0) {
                break answer.clone();
            }
            assert!(Instant::now() < deadline, "no answer came");
            std::thread::sleep(Duration::from_millis(2));
        };
        seen += 1;
        p.is(
            &format!("the answer on chart {tab}"),
            &said["answer"]["reason"],
            json!(want),
        );
    }
    // One wrong value among good ones changes nothing.
    for (asset, values, why) in [
        (
            None,
            json!({ "most": float("9"), "c": int(1) }),
            "no input c; it has most; b",
        ),
        (
            None,
            json!({ "most": float("9"), "b": float("1.5") }),
            "invalid type or value for input b",
        ),
        (None, json!({ "c": null }), "no input c"),
        (
            Some(SECOND),
            json!({ "most": float("9"), "b": int(3) }),
            "one value for every asset",
        ),
        (
            Some(SECOND),
            json!({ "b": null }),
            "one value for every asset",
        ),
        (
            Some("NOWHERE"),
            json!({ "most": float("9") }),
            "no chart traded NOWHERE",
        ),
    ] {
        let refused = p.set(asset, values.clone()).expect_err("refused");
        p.has(&format!("{asset:?} {values}"), &refused, why);
        let locks = p.locks();
        p.is(
            "nothing changed",
            &Probe::values(&locks[0]),
            json!([["most", "5", { "ETHUSDT": "0.25" }], ["b", 1, null]]),
        );
    }
    let taken = p.sets(Some(SECOND), json!({ "most": null }));
    p.is(
        "taken back",
        &Probe::values(&taken)[0],
        json!(["most", "5", {}]),
    );
    let again = p.sets(Some(SECOND), json!({ "most": null }));
    p.is(
        "again is no fault",
        &Probe::values(&again)[0],
        json!(["most", "5", {}]),
    );
    p.sets(None, json!({ "most": float("8"), "b": int(2) }));
    let back = p.sets(None, json!({ "most": null }));
    p.is(
        "the default again",
        &Probe::values(&back),
        json!([["most", "5", {}], ["b", 2, null]]),
    );
    let missing = p.call(
        "inputs.set",
        json!({ "script": "b.js", "values": { "most": null } }),
    );
    p.has(
        "one not watched",
        &missing.expect_err("no such lock"),
        "b.js",
    );
    p.done();
}

#[test]
fn what_script_check_says_of_the_new_options() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-check");
    let long = "k".repeat(40);
    // The options of one input in a lock, and what is wrong; empty when nothing.
    let rows: Vec<(String, &str)> = vec![
        (
            format!(
                "input.int('N', 1, {{ key: '{long}', unit: 'ticks', hint: 'h', looser: 'down', perAsset: false }})"
            ),
            "",
        ),
        (
            format!("input.int('N', 1, {{ key: '{long}k' }})"),
            "key must be",
        ),
        ("input.int('N n', 1, { key: null })".into(), "key must be"),
        ("input.int('N', 1, { key: null })".into(), "key must be"),
        ("input.int('N', 1, { key: 5 })".into(), "key must be"),
        ("input.int('N', 1, { key: '' })".into(), "key must be"),
        ("input.int('N', 1, { key: 'são' })".into(), "key must be"),
        (
            "input.int('N', 1, { unit: '1234567890123' })".into(),
            "unit must be",
        ),
        ("input.int('N', 1, { unit: null })".into(), "unit must be"),
        ("input.int('N', 1, { hint: '  ' })".into(), "hint must be"),
        (
            "input.int('N', 1, { looser: 'Up' })".into(),
            "looser must be",
        ),
        (
            "input.int('N', 1, { looser: null })".into(),
            "looser must be",
        ),
        (
            "input.int('N', 1, { perAsset: 1 })".into(),
            "perAsset must be",
        ),
        (
            "input.int('N', 1, { perasset: true })".into(),
            "`perasset` is not an option",
        ),
        (
            "input.time('N', '09:00', { key: 'n', looser: 'up', hint: 'h', perAsset: true })"
                .into(),
            "",
        ),
        (
            "input.time('N', '09:00', { unit: 'h' })".into(),
            "`unit` is not an option",
        ),
        (
            "input.bool('N', true, { key: 'n', looser: 'up', hint: 'h', perAsset: true })".into(),
            "",
        ),
        (
            "input.string('N', 'a', { key: 'n', hint: 'h', perAsset: true })".into(),
            "",
        ),
        (
            "input.color('N', '#ff0000', { key: 'n', hint: 'h', perAsset: true })".into(),
            "[\"n\"]",
        ),
        (
            "input.color('N', '#ff0000', { looser: 'up' })".into(),
            "`looser` is not an option",
        ),
        (
            "input.color('N', '#ff0000', { key: null })".into(),
            "key must be",
        ),
        (
            "input.int('N', 1, { key: 'n' }); input.int('N', 2, { key: 'm' })".into(),
            "two inputs share this title",
        ),
        (
            "input.int('N', 1); input.int('M', 2, { key: 'N' })".into(),
            "share the key N",
        ),
        (
            "input.int('N', 1); input.int('N', 2)".into(),
            "two inputs share",
        ),
        (
            "input.int('N', 1, { key: '__proto__' }); input.int('M', 1, { key: 'constructor' })"
                .into(),
            "",
        ),
    ];
    for (text, why) in rows {
        let source = format!("lock('x', {{}}, () => {{}}); {text};");
        let checked = p.host.invoke("script.check", &json!({ "source": source }));
        let checked = checked.unwrap_or_else(|(why, _)| json!({ "refused": why }));
        let said = format!(
            "ok {} {} {}",
            checked["ok"], checked["errors"], checked["inputs"]
        );
        p.has(&text, &said, if why.is_empty() { "ok true" } else { why });
    }
    // Nowhere but in a lock.
    for opens in ["indicator('x')", "strategy('x')"] {
        for (field, call) in [
            ("key", "input.int('N', 1, { key: 'n' })"),
            ("hint", "input.float('N', 1, { hint: 'n' })"),
            ("perAsset", "input.bool('N', true, { perAsset: true })"),
            ("looser", "input.time('N', '09:00', { looser: 'up' })"),
            ("unit", "input.int('N', 1, { unit: 'pts' })"),
        ] {
            let source = format!("{opens}; {call};");
            let checked = p.host.invoke("script.check", &json!({ "source": source }));
            let checked = checked.unwrap_or_else(|(why, _)| json!({ "errors": why }));
            let said = checked["errors"].to_string();
            p.has(&source, &said, &format!("`{field}` is not an option"));
            p.is(
                "no empty list",
                &json!(said.contains("use .")),
                json!(false),
            );
        }
    }
    // A key that is also the name of something every object has.
    p.watch(&says(
        "const a = input.int(\"A\", 1, { key: \"__proto__\" });\nconst b = input.int(\"B\", 2, { key: \"constructor\", perAsset: true });",
        "a, b",
    ));
    p.sets(None, json!({ "__proto__": int(7), "constructor": int(8) }));
    p.count();
    let said = p.buy(0);
    p.has("asked with such keys", &said, "7/8");
    p.done();
}

#[test]
fn a_set_value_stays_over_restarts_and_for_one_asset() {
    let _healthy = super::lock_count_tests::healthy();
    let mut p = Probe::new("probe-default-more");
    p.second(SessionSource::Live);
    let text = |default: i64| {
        let input = |name: &str| {
            format!(
                "const {name} = input.int(\"{name}\", {default}, {{ key: \"{name}\", perAsset: true }});\n"
            )
        };
        let inputs = ["passed", "same", "back", "never"].map(input).concat();
        says(&inputs, "passed, same, back, never")
    };
    p.watch(&text(40));
    // Set to a later default, to the one it has, set and taken back, never set.
    p.sets(
        None,
        json!({ "passed": int(50), "same": int(40), "back": int(50) }),
    );
    p.sets(None, json!({ "back": null }));
    p.sets(
        Some(SECOND),
        json!({ "passed": int(50), "same": int(40), "back": int(50) }),
    );
    p.sets(Some(SECOND), json!({ "back": null }));
    p.count();
    for default in [40, 50, 90] {
        let watched = p.watch(&text(default));
        p.is("nothing dropped", &watched["inputs_dropped"], Value::Null);
        for restarted in [false, true] {
            if restarted {
                p.restart();
                p.second(SessionSource::Live);
            }
            let locks = p.locks();
            p.is(
                &format!("default {default}, restarted {restarted}"),
                &Probe::values(&locks[0]),
                json!([
                    ["passed", 50, { "ETHUSDT": 50 }],
                    ["same", 40, { "ETHUSDT": 40 }],
                    ["back", default, {}],
                    ["never", default, {}]
                ]),
            );
            let want = format!("50/40/{default}/{default}");
            let (one, two) = (p.buy(0), p.buy(1));
            p.has("asked on the first", &one, &want);
            p.has("asked on the second", &two, &want);
        }
    }
    p.done();
}

#[test]
fn a_label_taken_over_for_one_asset() {
    let _healthy = super::lock_count_tests::healthy();
    for cap_first in [true, false] {
        let mut p = Probe::new("probe-label-asset");
        p.second(SessionSource::Live);
        let cap = "const cap = input.float(\"Cap\", 10, { key: \"cap\", perAsset: true });";
        let limit = "const limit = input.float(\"Limit\", 20, { perAsset: true });";
        let both = if cap_first {
            [cap, limit]
        } else {
            [limit, cap]
        };
        p.watch(&says(&both.join("\n"), "cap"));
        p.sets(None, json!({ "cap": float("70"), "Limit": float("50") }));
        p.sets(
            Some(SECOND),
            json!({ "cap": float("71"), "Limit": float("51") }),
        );
        p.restart();
        let new = p.watch(&says(
            "const cap = input.float(\"Limit\", 10, { key: \"cap\", perAsset: true });",
            "cap",
        ));
        p.is(
            "each under its key",
            &Probe::values(&new),
            json!([["cap", "70", { "ETHUSDT": "71" }]]),
        );
        let dropped = new["inputs_dropped"].to_string();
        p.has("the common one is said", &dropped, "Limit = 50");
        p.has("the asset's is said", &dropped, "Limit for ETHUSDT = 51");
        p.done();
    }
}
