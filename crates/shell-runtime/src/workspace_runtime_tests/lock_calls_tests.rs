//! `trade.lock.script.*` over a workspace: a lock file watched by name, orders
//! sent, the answers read back, across a restart.

use quantick_control::envelope::{ActorContext, ActorKind};
use quantick_control::id::{ConnectionId, PrincipalId, RequestId};
use quantick_control::limits::CONTROL_RUNTIME_ID_BYTES;
use quantick_control::wire::WireU64;
use quantick_control_handlers::indicator_host::{IndicatorOwner, Indicators};
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::lock_list::{self, LockList, LockLists};
use quantick_control_handlers::lock_script::{LockDesk, LockScripts, register};
use quantick_control_handlers::script_strategy::{ScriptStrategyHost, ScriptTab};
use quantick_control_handlers::{JournalAccess, TabDirectory, script_tools};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_indicators::InputValue;
use quantick_paper::PaperAccount;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_paper::report::SessionSource;
use quantick_session::lock_watch::inputs::InputChange;
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::watched_locks::FILE;
use quantick_trading::{LinkState, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::*;
use crate::workspace_owners::trading::{lock_desk, locks_listed};

/// Refuses under a stop as wide as the last bar, times an input.
const RANGE: &str = r#"lock("Range", { bars: { "1s": 2 } }, (ask) => {
  const bar = ask.bars["1s"][1];
  const wide = (bar.high - bar.low) * times;
  return ask.stops.length ? null : { refuse: `needs a stop of ${wide}` };
});
const times = input.float("Times", 1, { min: 0 });"#;

/// Uses the position without asking whether it is known.
const BLIND: &str = r#"lock("Blind", {}, (ask) => {
  return ask.position ? { warn: "again" } : null;
});"#;

pub(super) struct Host {
    pub(super) desk: Desk,
    lent: Lent,
    /// The window lends the list of a workspace with no chart.
    no_chart: bool,
    library: String,
    /// Every event journaled: its kind and payload.
    journal: Vec<(String, Value)>,
}

impl Lend<LockScripts> for Host {
    fn lend(&mut self) -> LockDesk<'_> {
        // The window's own, over the test's library.
        lock_desk(self.desk.owners(&mut self.lent), Some(&self.library))
    }
}

impl Lend<LockLists> for Host {
    fn lend(&mut self) -> LockList {
        match self.no_chart {
            true => LockList::default(),
            false => locks_listed(self.desk.owners(&mut self.lent), Some(&self.library)),
        }
    }
}

impl TabDirectory for Host {
    fn active_tab_index(&self) -> usize {
        self.desk.runtime.tabs.active_tab_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.desk.runtime.tabs.tab_position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.desk.runtime.tabs.tab_id_at(index)
    }
}

impl ScriptStrategyHost for Host {
    fn script_tab(&mut self, index: usize) -> Option<ScriptTab<'_>> {
        let tab = self.desk.runtime.tabs.runtime_mut(index);
        let strategies = &mut tab.core.market.strategies;
        let runtime = Some(crate::scripts::script_runtime());
        Some(ScriptTab::lend(
            strategies,
            Some(&self.library),
            runtime,
            [],
        ))
    }
}

impl Lend<Indicators> for Host {
    fn lend(&mut self) -> Box<dyn IndicatorOwner + '_> {
        panic!("a lock is no indicator")
    }
}

#[derive(Default)]
pub(super) struct Access(Vec<(String, Value)>);

impl JournalAccess for Access {
    fn record_event(&mut self, event: NewEvent) -> WireU64 {
        self.0.push((event.kind.to_string(), event.payload));
        WireU64::new(1)
    }
    fn now_unix_ms(&self) -> i64 {
        0
    }
    fn recorded_actor(&self) -> Option<(ActorKind, &str)> {
        None
    }
}

impl Host {
    /// A workspace whose watched locks are kept in `home`.
    pub(super) fn open(home: &ScratchDir) -> Self {
        let mut desk = Desk::new();
        desk.runtime.watched_locks.open(&home.join(FILE));
        let library = home.join("library").to_string_lossy().into_owned();
        Self {
            lent: Lent::new(&desk),
            no_chart: false,
            desk,
            library,
            journal: Vec::new(),
        }
    }

    /// The app closes and opens again over the same files.
    pub(super) fn restart(&mut self, home: &ScratchDir) {
        let zone = self.desk.runtime.tz;
        self.desk.runtime.save_at_exit();
        self.desk.runtime = runtime_in(&self.desk.dir);
        self.desk.runtime.tz = zone;
        self.desk.runtime.watched_locks.open(&home.join(FILE));
    }

    /// [`Self::invoke`] of `trade.lock.script.{name}`.
    fn call(&mut self, name: &str, input: &Value) -> Result<Value, (String, bool)> {
        self.invoke(&format!("trade.lock.script.{name}"), input)
    }

    /// The answer, or the refusal's words and whether it may be tried again.
    pub(super) fn invoke(&mut self, id: &str, input: &Value) -> Result<Value, (String, bool)> {
        let mut registry: ActionRegistry<Self, Access> = ActionRegistry::new();
        register(&mut registry).expect("docks");
        script_tools::register(&mut registry).expect("docks");
        lock_list::register(&mut registry).expect("docks");
        let actor = ActorContext {
            actor_kind: ActorKind::Agent,
            principal_id: PrincipalId::from_bytes([1; CONTROL_RUNTIME_ID_BYTES]),
            client_name: "an assistant".to_owned(),
            connection_id: ConnectionId::from_bytes([2; CONTROL_RUNTIME_ID_BYTES]),
            request_id: RequestId::new("request-1").expect("a literal request id"),
            reason: None,
            requested_at_unix_ms: 0,
        };
        let action = registry.lookup(id, 1).expect("docked");
        let mut access = Access::default();
        let answer = (action.handler)(self, &mut access, &actor, input);
        self.journal.append(&mut access.0);
        answer.map_err(|error| (error.message, error.retryable))
    }

    fn account(&mut self) -> &mut PaperAccount {
        let tab = self.desk.runtime.active_tab_mut();
        tab.paper.account_mut().borrow_mut()
    }

    /// One print a second at its own number, from `first` on.
    pub(super) fn prints(&mut self, first: u64, count: u64) {
        let print = |id: u64| quantick_engine::Trade {
            timestamp_ms: 1_798_460_000_000 + i64::try_from(id).expect("small") * 500,
            price: Decimal::from(100 + id),
            ..quantick_session::tab::test_support::trade(id)
        };
        let batch = FeedEvent::LiveBatch((first..first + count).map(print).collect());
        self.desk
            .runtime
            .active_tab_mut()
            .port
            .events
            .push_back(batch);
        self.desk.runtime.drain_tabs(&test_config());
    }

    pub(super) fn buy(&mut self) {
        let one = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
        self.account().try_place_intent(one).expect("it goes");
    }

    /// A second tab that plays a recording, months before, and is in view.
    fn open_recording(&mut self) {
        let plan = self.desk.runtime.tabs.plan_open();
        let mut tab = tab_in(&self.desk.dir, "recording", 20);
        let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
        account.set_session_source(SessionSource::Replay);
        self.desk.runtime.tabs.append(plan, tab);
        self.desk.runtime.tabs.select(1);
        self.desk.runtime.drain_tabs(&test_config());
    }

    /// The answers with a sequence above `after`, once `count` are in.
    fn answers(&mut self, after: u64, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.desk.runtime.drain_tabs(&test_config());
            let read = self.call("answers", &json!({ "after": after.to_string() }));
            let answers = read.expect("reads")["answers"].clone();
            let answers = answers.as_array().expect("a list").clone();
            if answers.len() >= count {
                return answers;
            }
            assert!(Instant::now() < deadline, "no answer came");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
fn an_agent_watches_a_lock_and_reads_what_it_would_have_said_across_a_restart() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls");
    home.write("library/range.js", RANGE);
    let mut host = Host::open(&home);
    host.prints(1, 6);
    host.buy();
    host.prints(7, 1);
    let read = host.call("answers", &json!({})).expect("reads");
    assert_eq!((&read["locks"], &read["answers"]), (&json!([]), &json!([])));

    let watched = host.call("watch", &json!({ "script": "range.js" }));
    let watched = watched.expect("a lock");
    assert_eq!(
        watched,
        json!({
            "row": "range.js",
            "script": "range.js",
            "asset": null,
            "title": "Range",
            "inputs": [{
                "name": watched["inputs"][0]["name"],
                "title": "Times",
                "value": { "type": "float", "value": "1" },
                "takes": r#"a number of 0 or more; {"type":"float","value":"1"} by default"#,
            }],
            "file": "same",
            "not_asked": null,
            "counts": false,
            "waits_until_next_session": false,
            "held": false,
        })
    );
    host.prints(8, 1);
    host.buy();
    host.prints(9, 1);
    let first = host.answers(0, 1).remove(0);
    assert_eq!(first["answer"]["says"], "refuse", "{first}");
    assert_eq!(first["answer"]["reason"], "needs a stop of 1");
    assert_eq!(first["order"], json!(null), "only watched");
    assert_eq!(
        (&first["route"], &first["replay"]),
        (&json!("sim"), &json!(false))
    );
    let question = &first["question"];
    assert_eq!(question["last"], json!({ "known": "108" }));
    assert_eq!(question["stops"], json!([]));
    assert_eq!(question["position"]["known"]["quantity"], "1");
    assert_eq!(question["bars"]["1s"]["known"]["newest"]["close"], "108");
    assert!(first["took_us"].is_string(), "{first}");

    // The inputs by name; one that does not fit changes nothing.
    let name = watched["inputs"][0]["name"].as_str().expect("a name");
    let times = |value: &str| json!({ "type": "float", "value": value });
    for (values, why) in [
        (json!({ "nothing": times("2") }), "it has Times"),
        (
            json!({ name: times("-1") }),
            "it takes a number of 0 or more",
        ),
    ] {
        let input = json!({ "row": "range.js", "values": values });
        let (refused, _) = host.call("inputs.set", &input).expect_err(why);
        assert!(refused.contains(why), "{input}: {refused}");
    }
    let input = json!({ "row": "range.js", "values": { name: times("5") } });
    let set = host.call("inputs.set", &input).expect("sets");
    assert_eq!(set["inputs"][0]["value"], times("5"));

    // The file changes; the text watched does not, also after a restart.
    home.write("library/range.js", BLIND);
    let kinds: Vec<_> = host.journal.iter().map(|(kind, _)| kind.clone()).collect();
    let journaled = [
        "trade.lock.script.watched",
        "trade.lock.script.inputs_changed",
    ];
    assert_eq!(kinds, journaled);
    drop(host);
    let mut host = Host::open(&home);
    let read = host.call("answers", &json!({})).expect("reads");
    let kept = &read["locks"][0];
    assert_eq!(
        (&kept["file"], &kept["title"]),
        (&json!("edited"), &json!("Range"))
    );
    assert_eq!(kept["inputs"][0]["value"], times("5"));
    host.prints(1, 6);
    host.buy();
    host.prints(7, 1);
    let after = host.answers(0, 1).remove(0);
    assert_eq!(after["answer"]["reason"], "needs a stop of 5", "{after}");

    std::fs::remove_file(home.join("library/range.js")).expect("removes");
    let library = host.library.clone();
    for (folder, file) in [
        (library, "missing"),
        // A folder that cannot be read says nothing of the file.
        (home.join(FILE).to_string_lossy().into_owned(), "unreadable"),
    ] {
        host.library = folder;
        let read = host.call("answers", &json!({})).expect("reads");
        assert_eq!(read["locks"][0]["file"], file);
    }
    let stop = json!({ "row": "range.js" });
    for stopped in [true, false] {
        let answer = host.call("stop", &stop).expect("answers");
        assert_eq!(answer["stopped"], stopped);
    }
    let kinds: Vec<_> = host.journal.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["trade.lock.script.stopped"],
        "the one that stopped it"
    );
    assert!(
        Host::open(&home)
            .desk
            .runtime
            .watched_locks
            .watch
            .locks()
            .is_empty()
    );
}

#[test]
fn an_edited_lock_keeps_the_values_its_text_still_takes_by_key() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls-keys");
    let text = |inputs: &str| format!("lock(\"Keyed\", {{}}, () => {{}});\n{inputs}");
    home.write(
        "library/keyed.js",
        &text(
            r#"const most = input.float("Most points", 5, { key: "most", unit: "pts", hint: "From the candle.", looser: "up" });
const few = input.int("Few", 1, { key: "few" });"#,
        ),
    );
    let mut host = Host::open(&home);
    host.prints(1, 1);
    let script = json!({ "script": "keyed.js" });
    let watched = host.call("watch", &script).expect("a lock");
    let most = &watched["inputs"][0];
    assert_eq!(
        (&most["name"], &most["title"], &most["unit"], &most["hint"]),
        (
            &json!("most"),
            &json!("Most points"),
            &json!("pts"),
            &json!("From the candle.")
        )
    );
    assert_eq!(most["looser"], "up");
    let few = &watched["inputs"][1];
    assert!(few.get("looser").is_none());

    let float = |value: &str| json!({ "type": "float", "value": value });
    let set = |values: Value| json!({ "row": "keyed.js", "values": values });
    let two = json!({ "type": "int", "value": 2 });
    (host.call(
        "inputs.set",
        &set(json!({ "most": float("7"), "few": two })),
    ))
    .expect("sets");

    // Another label and place, a lower limit for one, no more of the other.
    home.write(
        "library/keyed.js",
        &text(r#"const most = input.float("Farthest", 6, { key: "most", max: 8 });"#),
    );
    let again = host.call("watch", &script).expect("a lock");
    let most = &again["inputs"][0];
    assert_eq!(
        (&most["title"], &most["value"]),
        (&json!("Farthest"), &float("7"))
    );
    assert_eq!(
        again["inputs_dropped"],
        json!(["few = 2: the text has no such input now"])
    );
    let back = set(json!({ "most": null }));
    let back = host.call("inputs.set", &back).expect("its default");
    assert_eq!(back["inputs"][0]["value"], float("6"));
}

#[test]
fn an_agent_has_a_lock_count_and_reads_what_became_of_each_order() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls-count");
    home.write("library/range.js", &RANGE.replace("null", "undefined"));
    let mut host = Host::open(&home);
    let patient = super::lock_count_tests::patient;
    super::lock_count_tests::timed_by(&mut host.desk, patient, &home.join(FILE));
    let count = |counts: bool| json!({ "row": "range.js", "counts": counts });
    let unknown = host
        .call("count", &count(true))
        .expect_err("not watched yet");
    assert!(
        unknown.0.contains("trade.lock.script.answers"),
        "{unknown:?}"
    );
    host.call("watch", &json!({ "script": "range.js" }))
        .expect("a lock");
    host.prints(1, 6);
    let counted = host.call("count", &count(true)).expect("counts");
    let expected = |counts: bool, waits: bool| json!({ "row": "range.js", "counts": counts, "waits_until_next_session": waits });
    assert_eq!(counted, expected(true, false));

    // Nothing was traded, but it is an agent that asks.
    let off = host.call("count", &count(false));
    assert_eq!(off, Ok(expected(false, true)));
    host.prints(7, 1);
    let on = host.call("count", &count(true));
    assert_eq!(on, Ok(expected(true, false)));
    host.prints(8, 1);
    let one = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
    let refused = host.account().try_place_intent(one).expect_err("no stop");
    assert!(
        refused.sentence().contains("Range: needs a stop of"),
        "{}",
        refused.sentence()
    );
    let stop = quantick_trading::Bracket::whole(Some(Decimal::from(50)), None);
    host.account()
        .try_place_intent(one.with_bracket(stop))
        .expect("it has one");
    let answers = host.answers(0, 2);
    assert_eq!(answers[0]["order"], json!({ "became": "refused" }));
    assert_eq!(
        answers[1]["order"],
        json!({ "became": "sent", "quantity": "1" })
    );
    assert_eq!(answers[1]["answer"]["says"], "nothing");

    // The day has a trade: it counts as it did until the next session date.
    let times = |value: &str| json!({ "type": "float", "value": value });
    let set = json!({ "row": "range.js", "values": { "Times": times("2") } });
    let set = host.call("inputs.set", &set).expect("sets");
    let read = host.call("answers", &json!({})).expect("reads");
    for lock in [&set, &read["locks"][0]] {
        assert_eq!(lock["inputs"][0]["value"], times("2"));
        let today = &lock["inputs_in_force"][0];
        assert_eq!(
            (&today["name"], &today["value"]),
            (&json!("Times"), &times("1"))
        );
    }

    // Back to today's inputs, under an edited text: only the text waits.
    let back = json!({ "row": "range.js", "values": { "Times": times("1") } });
    host.call("inputs.set", &back).expect("sets");
    let text = format!("{}\n// edited", RANGE.replace("null", "undefined"));
    home.write("library/range.js", &text);
    let again = host
        .call("watch", &json!({ "script": "range.js" }))
        .expect("a lock");
    assert_eq!(again["waits_until_next_session"], true);
    assert_eq!(again["inputs_in_force"], json!(null), "{again}");
    for (call, input) in [
        ("count", count(false)),
        ("stop", json!({ "row": "range.js" })),
    ] {
        let answer = host.call(call, &input).expect("answers");
        assert_eq!(answer["waits_until_next_session"], true, "{call}");
        let read = host.call("answers", &json!({})).expect("reads");
        assert_eq!(read["counting_today"], json!(["range.js"]), "{call}");
        assert_eq!(read["decisions_problem"], json!(null));
    }
    let kinds = host.journal.iter().map(|(kind, _)| kind.as_str());
    assert_eq!(
        kinds.filter(|kind| kind.ends_with("count_changed")).count(),
        4
    );
}

#[test]
fn the_inputs_in_force_are_those_of_the_day_of_the_chart_in_view() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls-recording");
    let mut host = Host::open(&home);
    super::lock_count_tests::timed_by(
        &mut host.desk,
        super::lock_count_tests::patient,
        &home.join(FILE),
    );
    // By the trader: what an agent changes waits on a recording too.
    let locks = &mut host.desk.runtime.watched_locks;
    let source = RANGE.replace("null", "undefined");
    (locks.watch("range.js", &source, None, None, false)).expect("a lock");
    locks.count("range.js", true, false).expect("counts");
    host.prints(1, 6);
    let one = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
    let stop = quantick_trading::Bracket::whole(Some(Decimal::from(50)), None);
    host.account()
        .try_place_intent(one.with_bracket(stop))
        .expect("it has a stop");
    host.prints(7, 1);
    let change = InputChange {
        name: "Times".to_owned(),
        value: Some(InputValue::Float(2.0)),
    };
    let locks = &mut host.desk.runtime.watched_locks;
    locks
        .set_inputs("range.js", &[change], false)
        .expect("sets");
    let in_force = |host: &mut Host| {
        let read = host.call("answers", &json!({})).expect("reads");
        read["locks"][0]["inputs_in_force"][0]["value"]["value"].clone()
    };
    assert_eq!(in_force(&mut host), "1", "the live day has a trade");
    host.open_recording();
    assert_eq!(in_force(&mut host), json!(null), "a day of its own");
}

#[test]
fn the_list_of_locks_names_the_account_and_says_a_missing_chart_or_an_unread_list() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-list-window");
    let mut host = Host::open(&home);
    host.prints(1, 1);
    let list = host.invoke("trade.lock.list", &json!({})).expect("reads");
    assert_eq!(list["account"], "sim");
    let (venue, _script) = broker(TradeMode::Demo);
    host.account().attach_broker(venue);
    let list = host.invoke("trade.lock.list", &json!({})).expect("reads");
    assert_eq!(list["account"], "demo");
    host.no_chart = true;
    let refused = host.invoke("trade.lock.list", &json!({}));
    let why = "this window has no chart open".to_owned();
    assert_eq!(refused, Err((why, true)));

    home.write(FILE, "version = 9\n");
    let mut host = Host::open(&home);
    let list = host.invoke("trade.lock.list", &json!({})).expect("reads");
    let why = list["list_problem"].as_str().unwrap_or_default();
    assert!(why.contains("newer quantick"), "{list}");
}

#[test]
fn a_fact_the_broker_cannot_say_is_missing_with_its_reason_and_no_account_is_named() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls-broker");
    home.write("library/blind.js", BLIND);
    let mut host = Host::open(&home);
    host.call("watch", &json!({ "script": "blind.js" }))
        .expect("a lock");
    host.prints(1, 4);
    let (venue, script) = broker(TradeMode::Real);
    host.account().attach_broker(venue);
    {
        let mut script = std::cell::RefCell::borrow_mut(&script);
        script.login = Some(9_876_543);
        script.server = Some("Somewhere-Live7");
    }
    host.buy();
    host.prints(5, 1);
    std::cell::RefCell::borrow_mut(&script).link = Some(LinkState::Lost);
    let one = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
    let _ = host.account().try_place_intent(one);
    host.prints(6, 1);
    let answers = host.answers(0, 2);
    for (name, why) in [
        ("step", "no size step is set for this market"),
        (
            "position",
            "the broker cannot say now, as it is not connected",
        ),
    ] {
        assert_eq!(answers[1]["question"][name], json!({ "missing": why }));
    }
    let read = host.call("answers", &json!({})).expect("reads");
    let told = format!("{read} {:?}", host.journal);
    for named in ["9876543", "Somewhere"] {
        assert!(!told.contains(named), "{named} in {told}");
    }
    for answer in &answers {
        assert_eq!(answer["route"], "real");
        for name in answer["missing"].as_array().expect("a list") {
            let fact = &answer["question"][name.as_str().expect("a name")];
            let why = fact["missing"].as_str();
            assert!(why.is_some_and(|why| !why.is_empty()), "{name}: {answer}");
        }
    }
}

#[test]
fn a_call_that_cannot_be_carried_out_says_why() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-calls-refused");
    home.write("library/chart.js", "indicator(\"not a lock\");");
    home.write("library/range.js", RANGE);
    let mut host = Host::open(&home);
    for (call, input, why) in [
        (
            "watch",
            json!({ "script": "chart.js" }),
            "indicator(). Fix: open with one of",
        ),
        (
            "watch",
            json!({ "script": "nowhere.js" }),
            "nowhere.js is not in the script library; strategy.script.list names",
        ),
        (
            "watch",
            json!({ "script": "range" }),
            "such as \"range.js\"",
        ),
        (
            "inputs.set",
            json!({ "row": "range.js", "values": {} }),
            "range.js",
        ),
        ("answers", json!({ "limit": 0 }), "1 to 256"),
    ] {
        let (refused, _) = host.call(call, &input).expect_err(call);
        assert!(refused.contains(why), "{call} {input}: {refused}");
    }
    assert!(host.journal.is_empty() && !home.join(FILE).exists());

    // A newer quantick's list is neither read as empty nor written over.
    home.write(FILE, "version = 9\n");
    let mut host = Host::open(&home);
    let read = host.call("answers", &json!({})).expect("reads");
    let problem = read["list_problem"]
        .as_str()
        .expect("it is said")
        .to_owned();
    assert!(problem.contains("newer quantick"), "{problem}");
    let refused = host.call("watch", &json!({ "script": "range.js" }));
    assert_eq!(refused.expect_err("kept"), (problem.clone(), false));
    for (call, input) in [
        ("stop", json!({ "row": "range.js" })),
        ("inputs.set", json!({ "row": "range.js", "values": {} })),
    ] {
        let refused = host.call(call, &input).expect_err("the file may hold it");
        assert_eq!(refused, (problem.clone(), false), "{call}");
    }
    let kept = std::fs::read_to_string(home.join(FILE)).expect("there");
    assert_eq!(kept, "version = 9\n");
}

#[test]
fn what_stands_without_an_order_is_checked_and_read_by_name() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-standing");
    let mut host = Host::open(&home);
    let summary = |host: &mut Host, name: &str, source: &str| {
        let save = json!({ "name": name, "source": source, "role": "lock" });
        let saved = host.invoke("script.save", &save).expect("saved");
        saved["summary"].as_str().expect("a summary").to_owned()
    };
    let silent = r#"lock("Silent", { standing: true }, (ask) => {
  if (ask.kind === "entry") return { warn: "careful" };
});"#;
    let said = summary(&mut host, "silent.js", silent);
    assert!(said.contains("kind \"standing\""), "{said}");
    let shut = r#"lock("Shut", { standing: true }, () => ({ refuse: "shut" }));"#;
    let said = summary(&mut host, "shut.js", shut);
    assert!(!said.contains("WARNING"), "{said}");
    let shut = json!({ "script": "shut.js" });
    host.call("watch", &shut).expect("watched");
    host.call("count", &json!({ "row": "shut.js", "counts": true }))
        .expect("counts");
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut first = 1;
    let standing = loop {
        assert!(Instant::now() < deadline, "no answer came");
        crate::metrics::pin_wall_clock(Some(
            1_798_460_000_000 + i64::try_from(first).expect("small") * 500,
        ));
        host.prints(first, 1);
        first += 1;
        let read = host.call("answers", &json!({})).expect("reads");
        if let Some(said) = read["locks"][0]["standing"].as_str() {
            break said.to_owned();
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(standing, "refuse: shut");
    let list = host.invoke("trade.lock.list", &json!({})).expect("reads");
    let rows = list["locks"].as_array().expect("a list");
    let shut = rows.iter().find(|row| row["id"] == "shut.js");
    assert_eq!(
        shut.map(|row| &row["now"]),
        Some(&json!({ "word": "refuses", "text": "shut" })),
        "{list}"
    );
}
