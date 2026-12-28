//! Throwaway test of the built-in plugins' doors through the whole window. The
//! texts are copied by hand from origin/main at 16ca166c0.

use egui_phosphor::regular as icons;
use quantick_control::error::codes;
use quantick_control_handlers::{trade_kill, trade_lock};
use quantick_control_local::client::{ConnectOptions, discover_in};
use quantick_control_wire::command::Invoke;
use quantick_paper::trading_lock::store::{HostedLock, save_rules};
use quantick_paper::trading_lock::{ClockTime, LockMode, LockRules, LossBasis, Preset};
use quantick_shell_runtime::hand_calls::Hand as _;
use serde_json::{Value, json};

use super::*;

const KEYS: [&str; 9] = [
    "daily_loss.limit_points",
    "daily_loss.contract_margin_points",
    "daily_loss.final_contract_points",
    "auto_flatten.overshoot_points",
    "max_size.contracts",
    "stop.max_points_per_contract",
    "pause.after_losses",
    "pause.minutes",
    "cutoff.at",
];

/// Every number different, in the order of [`KEYS`].
const TYPED: [&str; 9] = ["9011", "211", "111", "71", "3", "411", "4", "17", "11:35"];

fn odd_rules() -> LockRules {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = 9011.into();
    rules.daily_loss.contract_margin_points = 211.into();
    rules.daily_loss.final_contract_points = 111.into();
    rules.auto_flatten.overshoot_points = 71.into();
    rules.max_size.contracts = 3.into();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = 411.into();
    rules.pause.after_losses = 4;
    rules.pause.minutes = 17;
    rules.cutoff.at = ClockTime::hm(11, 35);
    rules
}

/// The app under `rules`, read from their file.
fn under(dir: &std::path::Path, rules: &LockRules) -> (QuantickApp, egui::Context) {
    let (mut app, _commands) = app_with_history(4);
    let file = dir.join("trading-lock.toml");
    save_rules(&file, rules).expect("saved");
    app.runtime.lock = HostedLock::open(file, dir.join("day.toml"));
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.runtime.drain_tabs(&app.config);
    run_frame(&mut app, &ctx);
    (app, ctx)
}

fn open_window(app: &mut QuantickApp, ctx: &egui::Context) {
    let open = Invoke {
        id: "window.open",
        version: 1,
        input: json!({ "id": "discipline" }),
    };
    app.as_window().invoke(open).expect("it opens");
    for _ in 0..4 {
        run_frame(app, ctx);
    }
    assert!(app.chrome.discipline.is_some());
}

/// Every text painted with its rectangle, from `first` to `last`.
fn between(output: &egui::FullOutput, first: &str, last: &str) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) if !text.galley.text().is_empty() => {
                found.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut found);
    }
    let from = found.iter().position(|(text, _)| text == first);
    let from = from.unwrap_or_else(|| panic!("no {first:?} in {found:?}"));
    let to = found[from..].iter().position(|(text, _)| text == last);
    let to = to.unwrap_or_else(|| panic!("no {last:?} in {found:?}"));
    found[from..=from + to].to_vec()
}

fn window(app: &mut QuantickApp, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    between(&run_frame(app, ctx), "PRESET", "Save")
}

fn words(texts: &[(String, egui::Rect)]) -> Vec<&str> {
    texts.iter().map(|(text, _)| text.as_str()).collect()
}

fn find(texts: &[(String, egui::Rect)], words: &str) -> egui::Rect {
    let at = texts.iter().find(|(text, _)| text == words);
    at.unwrap_or_else(|| panic!("{words:?} in {texts:?}")).1
}

fn press(app: &mut QuantickApp, ctx: &egui::Context, label: &str) {
    let output = run_frame(app, ctx);
    let at = painted_text_center(&output, label).expect(label);
    click_sized(app, ctx, TEST_WINDOW, at);
    run_frame(app, ctx);
}

/// The first words of each rule's sentence, in the window's order.
const FIRST_WORDS: [&str; 6] = [
    "Lock the day at a loss of",
    "Flatten everything once the day, open positions included, passes the limit by",
    "Hold at most",
    "Every entry carries a stop, at most",
    "After",
    "From",
];

fn main_texts() -> Vec<String> {
    let mut texts: Vec<String> = [
        "PRESET",
        "Off",
        "Light",
        "Standard",
        "Strict",
        "Custom",
        "your own numbers",
        "RULES",
        "Lock the day at a loss of",
        "9011",
        "pts, counted as",
        "net result",
        "- size each entry at",
        "211",
        "pts a contract, a last one while",
        "111",
        "pts are left",
        "Points times contracts, open positions included. An entry over the size left is trimmed to it; a stop that would lose more than is left, overshoot included, is refused. Entries stop until tomorrow.",
        "Flatten everything once the day, open positions included, passes the limit by",
        "71",
        "pts",
        "Needs the day loss limit on. Fires once per session date on SIM, DEMO and REAL; the day stays locked. Warn mode only says so.",
        "Hold at most",
        "3",
        "contracts",
        "Open, working and in-flight orders count. A larger order is trimmed to fit; a close is never cut.",
        "Every entry carries a stop, at most",
        "411",
        "pts per contract away",
        "An entry without a stop is refused.",
        "After",
        "4",
        "losing positions in a row, pause entries for",
        "17",
        "min",
        "Reversals wait too. Closing, reducing and cancelling never wait.",
        "From",
        "11:35",
        "no entries while",
        "the day is negative",
        "or the last position lost",
        "Local time. Once it trips, entries stop until tomorrow, whatever closes later; closing and reducing never wait.",
        "When a rule trips",
        "refuse the order",
        "warn only",
        "The lock judges SIM, DEMO and REAL alike.",
    ]
    .map(str::to_owned)
    .to_vec();
    texts.push(format!(
        "{} Changes apply now while you are flat and before the day's first trade; otherwise tomorrow. Loosening a rule cannot unlock today. The day ends at midnight in the app's time zone.",
        icons::LOCK
    ));
    texts.extend(["Lock now", "Save"].map(str::to_owned));
    texts
}

#[test]
fn the_discipline_window_paints_mains_words_in_mains_order() {
    let dir = crate::scratch::ScratchDir::new("doors-words");
    let (mut app, ctx) = under(dir.path(), &odd_rules());
    open_window(&mut app, &ctx);
    let painted = window(&mut app, &ctx);
    assert_eq!(words(&painted), main_texts());
}

fn switches(app: &QuantickApp) -> [bool; 6] {
    let form = app.chrome.discipline.as_ref().expect("open");
    let rules = form.rules().expect("the numbers read");
    [
        rules.daily_loss.enabled,
        rules.auto_flatten.enabled,
        rules.max_size.enabled,
        rules.stop.enabled,
        rules.pause.enabled,
        rules.cutoff.enabled,
    ]
}

#[test]
fn each_switch_number_choice_and_flag_edits_its_own_rule_and_save_keeps_them() {
    let dir = crate::scratch::ScratchDir::new("doors-fields");
    let (mut app, ctx) = under(dir.path(), &odd_rules());
    open_window(&mut app, &ctx);

    for (at, first) in FIRST_WORDS.iter().enumerate() {
        let before = switches(&app);
        let painted = window(&mut app, &ctx);
        let left = find(&painted, "PRESET").left();
        let row = find(&painted, first);
        // The box stands before the words, at the left of the form.
        let spot = egui::pos2(left + 8.0, row.top() + 5.0);
        click_sized(&mut app, &ctx, TEST_WINDOW, spot);
        run_frame(&mut app, &ctx);
        let mut wanted = before;
        wanted[at] = !before[at];
        assert_eq!(switches(&app), wanted, "the switch of {first:?}");
    }

    let texts = |app: &mut QuantickApp| {
        let form = app.chrome.discipline.as_mut().expect("open");
        KEYS.map(|key| form.text_mut(key).clone())
    };
    assert_eq!(texts(&mut app), TYPED);
    for (at, typed) in TYPED.iter().enumerate() {
        let painted = window(&mut app, &ctx);
        let spot = find(&painted, typed).center();
        let before = texts(&mut app);
        click_sized(&mut app, &ctx, TEST_WINDOW, spot);
        run_frame_with_events(&mut app, &ctx, vec![egui::Event::Text("1".to_owned())]);
        let mut after = texts(&mut app);
        assert_ne!(after[at], before[at], "{} was typed in", KEYS[at]);
        after[at].clone_from(&before[at]);
        assert_eq!(after, before, "only {} changed", KEYS[at]);
        let form = app.chrome.discipline.as_mut().expect("open");
        *form.text_mut(KEYS[at]) = (*typed).to_owned();
        run_frame(&mut app, &ctx);
    }

    let flags = |app: &QuantickApp| {
        let form = app.chrome.discipline.as_ref().expect("open");
        let cutoff = form.rules().expect("reads").cutoff;
        [cutoff.when_day_negative, cutoff.when_last_trade_lost]
    };
    let was = flags(&app);
    press(&mut app, &ctx, "the day is negative");
    assert_eq!(flags(&app), [!was[0], was[1]]);
    press(&mut app, &ctx, "the day is negative");
    press(&mut app, &ctx, "or the last position lost");
    assert_eq!(flags(&app), [was[0], !was[1]]);
    press(&mut app, &ctx, "or the last position lost");

    press(&mut app, &ctx, "net result");
    press(&mut app, &ctx, "fall from the day's best");
    let form = app.chrome.discipline.as_ref().expect("open");
    assert_eq!(form.basis(), LossBasis::Peak);
    press(&mut app, &ctx, "warn only");
    let form = app.chrome.discipline.as_ref().expect("open");
    assert_eq!(form.mode(), LockMode::Warn);

    let mut wanted = odd_rules();
    wanted.daily_loss.enabled = false;
    wanted.auto_flatten.enabled = !wanted.auto_flatten.enabled;
    wanted.max_size.enabled = true;
    wanted.stop.enabled = false;
    wanted.pause.enabled = true;
    wanted.cutoff.enabled = true;
    wanted.daily_loss.basis = LossBasis::Peak;
    wanted.mode = LockMode::Warn;
    let rows = journal_kinds(&app).len();
    press(&mut app, &ctx, "Save");
    assert!(app.chrome.discipline.is_none(), "saved and closed");
    assert_eq!(app.runtime.lock.handle.report().wanted(), &wanted);
    assert_eq!(journal_kinds(&app)[rows..], ["trade.lock.changed"]);
}

/// The card under the lamp, whose figures are `figures`.
fn card(app: &mut QuantickApp, ctx: &egui::Context, figures: &str) -> Vec<String> {
    press(app, ctx, figures);
    run_frame(app, ctx);
    let card = between(&run_frame(app, ctx), "DISCIPLINE · TODAY", "Lock now");
    card.into_iter().map(|(text, _)| text).collect()
}

#[test]
fn the_lamp_and_its_card_read_and_act_as_on_main_and_the_kill_switch_lies_over_them() {
    let dir = crate::scratch::ScratchDir::new("doors-lamp");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let (mut app, ctx) = under(dir.path(), &standard);
    let bar = painted_text(&run_frame(&mut app, &ctx));
    for painted in [icons::LOCK_OPEN, "DAY", "0 / -1000"] {
        let times = bar.iter().filter(|text| *text == painted).count();
        assert_eq!(times, 1, "{painted:?} in {bar:?}");
    }

    let texts = card(&mut app, &ctx, "0 / -1000");
    assert!(texts[1].starts_with("SIM"), "{texts:?}");
    let rows = [
        "Result",
        "0",
        "pts x contracts, today",
        "Day loss",
        "0 of -1000 pts",
        "1000 pts left before the day locks - counted as net result",
        "Size now",
        "up to 2 contracts",
        "open, working and in-flight orders count",
        "Stop",
        "required, at most 500 pts per contract",
        "an entry without one is refused",
        "Pause after losses",
        "10 min after 2 losing positions",
        "none running",
        "Losing run",
        "0 in a row",
        "losing closes in a row; a win or a pause starts it over",
        "When a rule trips",
        "refuse the order",
        "a breach refuses the order whole",
    ];
    assert_eq!(texts[2..2 + rows.len()], rows, "{texts:?}");
    let rest = &texts[2 + rows.len()..];
    let [lines @ .., note, open, lock] = rest else {
        panic!("{rest:?}")
    };
    let places = ["SIM TESTUSDT  day 0", "DEMO  day 0", "REAL  day 0"];
    assert_eq!(lines, places);
    assert_eq!(
        note,
        "Rule changes apply now, while flat until the day's first trade."
    );
    assert_eq!([open, lock], ["Discipline rules…", "Lock now"]);

    press(&mut app, &ctx, "Discipline rules…");
    assert!(app.chrome.discipline.is_some(), "the window opened");
    app.chrome.discipline = None;
    run_frame(&mut app, &ctx);

    let kept = journal_kinds(&app).len();
    card(&mut app, &ctx, "0 / -1000");
    press(&mut app, &ctx, "Lock now");
    let report = app.runtime.lock.handle.report();
    assert!(report.routes.iter().any(|row| row.manual), "locked");
    assert_eq!(journal_kinds(&app)[kept..], ["trade.lock.locked"]);
    let bar = painted_text(&run_frame(&mut app, &ctx));
    assert!(bar.iter().any(|text| text == "LOCKED"), "{bar:?}");
    assert!(bar.iter().any(|text| text == "day 0 / -1000"), "{bar:?}");
    let locked = card(&mut app, &ctx, "day 0 / -1000");
    assert!(locked.iter().any(|t| t == "no entries"), "{locked:?}");

    let trip = trade_kill::trip();
    app.as_window().invoke(trip).expect("the trader's hand");
    for _ in 0..2 {
        run_frame(&mut app, &ctx);
    }
    let bar = painted_text(&run_frame(&mut app, &ctx));
    assert!(bar.iter().any(|text| text == "KILL SWITCH"), "{bar:?}");
    assert!(!bar.iter().any(|text| text == "LOCKED"), "{bar:?}");
    // The card stood open; it is the same lamp's.
    let texts = between(&run_frame(&mut app, &ctx), "DISCIPLINE · TODAY", "Lock now");
    let said = words(&texts).join("|");
    assert!(said.contains("ill switch"), "{said}");
    assert!(said.contains("Discipline rules…"), "{said}");
}

fn list(input: Value) -> Invoke {
    Invoke {
        id: "plugin.list",
        version: 1,
        input,
    }
}

fn listed() -> Value {
    json!({ "plugins": [{
        "id": "trading-lock",
        "name": "Trading lock",
        "version": env!("CARGO_PKG_VERSION"),
        "doors": ["top_bar", "settings", "calls"],
        "calls": [
            "window.open",
            "trade.lock.lock_now",
            "trade.lock.set",
            "trade.lock.restore_last_good",
        ],
    }, {
        "id": "notes",
        "name": "Notes",
        "version": env!("CARGO_PKG_VERSION"),
        "doors": ["top_bar", "calls", "storage"],
        "calls": ["window.open"],
    }] })
}

fn wrong_inputs() -> Vec<Value> {
    vec![
        json!({ "id": "trading-lock" }),
        json!({ "plugins": [] }),
        json!([]),
        json!([1]),
        json!("x"),
        json!(null),
        json!(7),
    ]
}

/// What a read must not change: the journal, the lock, the open window.
fn state(app: &QuantickApp) -> (Vec<String>, String, bool) {
    let report = app.runtime.lock.handle.report();
    let open = app.chrome.discipline.is_some();
    (journal_kinds(app), format!("{report:?}"), open)
}

fn trace_lines(dir: &std::path::Path) -> usize {
    let trace = std::fs::read_to_string(dir.join("20260316.csv.control-trace.jsonl"));
    trace.map_or(0, |text| text.lines().count())
}

#[test]
fn the_list_answers_the_trader_and_a_reading_agent_on_a_live_and_a_replay_tab() {
    let dir = crate::scratch::ScratchDir::new("doors-list");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let (mut app, ctx) = under(dir.path(), &standard);
    let directory = gateway_test_directory("doors-list");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let only_observe = [quantick_control::id::PermissionId::new("observe").unwrap()];
    let options = ConnectOptions::observer(
        "quantick integration test",
        env!("CARGO_PKG_VERSION"),
        only_observe.into_iter().collect(),
    );
    let found = discover_in(&directory, &options).unwrap();
    let mut agent = found.select(None).unwrap();
    for replay in [false, true] {
        if replay {
            let link = quantick_feed::replay::test_support::detached_link(recording_at(dir.path()));
            crate::shell::play_detached(app.active_tab_mut(), link);
            run_frame(&mut app, &ctx);
        }
        let before = state(&app);
        let by_hand = app.as_window().invoke(list(json!({})));
        assert_eq!(by_hand.expect("answers"), listed(), "replay {replay}");
        let answer = remote_call(&mut app, &ctx, &mut agent, "plugin.list", json!({}));
        assert_eq!(success_result(&answer), listed(), "replay {replay}");
        assert_eq!(state(&app), before, "a read, replay {replay}");
        let traced = trace_lines(dir.path());
        for wrong in wrong_inputs() {
            let refused = app.as_window().invoke(list(wrong.clone()));
            let refused = refused.expect_err("refused");
            assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{wrong}");
            pause_one_request_interval();
            let answer = remote_call(&mut app, &ctx, &mut agent, "plugin.list", wrong.clone());
            let refused = response_error(&answer);
            assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{wrong}");
        }
        assert_eq!(state(&app), before, "refused, replay {replay}");
        assert_eq!(trace_lines(dir.path()), traced, "nor traced");
    }
    disable_test_gateway(&mut app, &ctx);
}

/// A window playing a recording from `dir`.
fn playing(dir: &std::path::Path) -> (QuantickApp, egui::Context) {
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let (mut app, ctx) = under(dir, &standard);
    let link = quantick_feed::replay::test_support::detached_link(recording_at(dir));
    crate::shell::play_detached(app.active_tab_mut(), link);
    run_frame(&mut app, &ctx);
    (app, ctx)
}

fn lock_read() -> Invoke {
    Invoke {
        id: "trade.lock.read",
        version: 1,
        input: json!({}),
    }
}

/// Lines each read adds to the recording's control trace.
#[test]
fn on_a_recording_the_list_writes_nothing_beside_the_recording() {
    let dir = crate::scratch::ScratchDir::new("doors-trace");
    let (mut app, _ctx) = playing(dir.path());
    let zero = trace_lines(dir.path());
    app.as_window().invoke(lock_read()).expect("answers");
    let one = trace_lines(dir.path());
    app.as_window().invoke(list(json!({}))).expect("answers");
    let list_wrote = trace_lines(dir.path()) - one;
    let lock_wrote = one - zero;
    assert_eq!(list_wrote, 0, "trade.lock.read wrote {lock_wrote}");
}

#[test]
fn on_a_recording_whose_trace_cannot_be_written_the_list_still_answers() {
    let dir = crate::scratch::ScratchDir::new("doors-blocked");
    let (mut app, _ctx) = playing(dir.path());
    std::fs::create_dir(dir.path().join("20260316.csv.control-trace.jsonl")).unwrap();
    let lock = app.as_window().invoke(lock_read()).map(drop);
    let answer = app.as_window().invoke(list(json!({})));
    assert_eq!(answer, Ok(listed()), "trade.lock.read answers {lock:?}");
}

#[test]
fn every_call_the_list_names_is_one_the_running_app_takes() {
    let dir = crate::scratch::ScratchDir::new("doors-calls");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let (mut app, ctx) = under(dir.path(), &standard);
    let answer = app.as_window().invoke(list(json!({}))).expect("answers");
    let plugins = answer["plugins"].as_array().expect("a list").clone();
    let mut ask = |id: &str, input: Value| {
        let id: &'static str = Box::leak(id.to_owned().into_boxed_str());
        let call = Invoke {
            id,
            version: 1,
            input,
        };
        app.as_window().invoke(call)
    };
    let unknown = ask("trade.lock.nothing", json!({})).expect_err("no such call");
    assert_eq!(unknown.code.as_str(), codes::CAPABILITY_UNKNOWN);
    for call in plugins.iter().flat_map(|p| p["calls"].as_array().unwrap()) {
        let id = call.as_str().expect("an id");
        let refused = ask(id, json!({ "zzz": 1 })).expect_err(id);
        assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{id}");
    }
    ask("window.open", json!({ "id": "discipline" })).expect("opens");
    let light = trade_lock::set_rules(Preset::Light.rules(LockMode::Refuse));
    ask("trade.lock.set", light.input).expect("sets");
    ask("trade.lock.lock_now", json!({})).expect("locks");
    run_frame(&mut app, &ctx);
    assert!(app.chrome.discipline.is_some());
    let report = app.runtime.lock.handle.report();
    assert!(report.routes.iter().any(|row| row.manual), "locked");
}

/// A second plugin's lamp stands beside the lock's; its card opens, sends the
/// call it lists and shows no button for one it does not.
#[test]
fn a_second_plugins_lamp_and_card_work_beside_the_locks() {
    let dir = crate::scratch::ScratchDir::new("doors-second");
    let standard = Preset::Standard.rules(LockMode::Refuse);
    let (mut app, ctx) = under(dir.path(), &standard);
    let wide = egui::vec2(2200.0, 900.0);
    let shown = |app: &mut QuantickApp| {
        run_sized_frame(app, &ctx, wide, Vec::new());
        painted_text(&run_sized_frame(app, &ctx, wide, Vec::new()))
    };
    let press = |app: &mut QuantickApp, label: &str| {
        let output = run_sized_frame(app, &ctx, wide, Vec::new());
        let at = painted_text_center(&output, label).expect(label);
        click_sized(app, &ctx, wide, at);
    };
    let bar = shown(&mut app);
    let at = |word: &str| bar.iter().position(|text| text == word);
    assert!(at("DAY").is_some() && at("DAY") < at("NOTES"), "{bar:?}");
    press(&mut app, "NOTES");
    let card = shown(&mut app);
    assert!(card.iter().any(|text| text == "three notes"), "{card:?}");
    assert!(!card.iter().any(|text| text == "Not listed"), "{card:?}");
    press(&mut app, "Open from notes");
    run_sized_frame(&mut app, &ctx, wide, Vec::new());
    assert!(app.chrome.discipline.is_some(), "the call it lists went");
}
