use super::*;
use crate::script_strategy::tests::{Window, call, window};
use crate::strategy_desk::tests::docked;
use crate::test_support::FakeAccess;
use quantick_indicators::javascript::{ENTRY_RISK_LOCK, LOCK_TEMPLATE, TEMPLATES};
use quantick_indicators::script_runtime::{
    NOT_JAVASCRIPT, Script, ScriptFault, ScriptLimits, ScriptRuntime,
};
use serde_json::{Value, json};

/// An engine that declares what the source names: `strategy("` a strategy,
/// `lock("Ring"` a lock of five one-minute bars, which refuses every order,
/// throws at `// boom` or says nothing at `// mute`, else an indicator; `const = ;` does not parse and `throw` throws on every
/// bar, both on the wrapped body's line 3 (the source's line 2). `crawl` takes
/// a whole bar's fuel for each bar and throws on its 30th. Only the shell
/// links the real one.
pub(crate) struct Engine;

struct Declared(&'static str, bool);

/// The lock that says nothing.
const MUTE: &str = "mute lock";

/// The `crawl` script; its state is the bars it has run.
struct Slow;

impl Script for Slow {
    fn call(&mut self, _: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        let Some(bars) = input["bars"].as_array() else {
            return Declared("indicator", false).call("", input, 0);
        };
        if bars.len() > 1 {
            return Err(ScriptFault::OutOfFuel);
        }
        let ran = input["state"].as_str().map_or(1, |bars| bars.len() + 1);
        if ran == 30 {
            return Declared("indicator", true).call("__quantickRun", input, 0);
        }
        Ok(json!({"results": [[[], [], null]], "state": "x".repeat(ran)}))
    }
}

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        if source.contains("const = ;") {
            return Err(ScriptFault::Syntax {
                message: "unexpected token".into(),
                lines: vec![3],
            });
        }
        if source.contains("crawl;") {
            return Ok(Box::new(Slow));
        }
        let kind = if source.contains("// mute") {
            MUTE
        } else if source.contains("strategy(\"") {
            "strategy"
        } else if source.contains("lock(\"Ring\"") {
            return Ok(Box::new(Declared("lock", source.contains("// boom"))));
        } else {
            "indicator"
        };
        Ok(Box::new(Declared(kind, source.contains("throw"))))
    }
}

impl Script for Declared {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook == "__quantickAsk" && self.0 == MUTE {
            return Ok(json!(["nothing"]));
        }
        if hook == "__quantickAsk" {
            let ask = &input["ask"];
            let why = match ask["price"]["unknown"].as_str() {
                Some(why) => format!("ask.price is not known: {why}"),
                None if self.1 => "boom".to_owned(),
                None => return Ok(json!(["refuse", ask["side"]])),
            };
            return Err(ScriptFault::Thrown {
                message: why,
                lines: vec![3],
            });
        }
        if self.1 && hook == "__quantickRun" {
            return Err(ScriptFault::Thrown {
                message: "boom".into(),
                lines: vec![3],
            });
        }
        Ok(json!({
            "declared": {"kind": if self.0 == MUTE { "lock" } else { self.0 }, "title": "Ring", "overlay": false, "bars": [["1m", 5]]},
            "inputs": [],
            "plots": [],
        }))
    }
}

pub(crate) static ENGINE: Engine = Engine;

/// A window lending the real engine over an empty strategy library.
fn js_window(scratch: &crate::scratch::ScratchDir) -> Window {
    let mut window = window();
    window.runtime = Some(&ENGINE);
    window.dir = Some(scratch.path().to_string_lossy().into_owned());
    window
}

fn template(role: &str) -> &'static str {
    (TEMPLATES.iter().find(|(name, _)| *name == role))
        .map(|(_, source)| *source)
        .expect(role)
}

fn refusal<C: Call<Window>>(input: Value) -> String {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let error = call(docked::<C, Window>(), &mut window, &mut access, input).expect_err("refused");
    error.message
}

#[test]
fn the_api_answers_the_contract_and_one_template_per_role() {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let api = call(docked::<ApiInput, _>(), &mut window, &mut access, json!({})).expect("reads");
    assert_eq!(api["contract"], CONTRACT);
    let roles: Vec<&Value> = (api["templates"].as_array().expect("templates").iter())
        .map(|template| &template["role"])
        .collect();
    assert_eq!(
        roles,
        [&json!("indicator"), &json!("alarm"), &json!("strategy")]
    );
    assert_eq!(
        api["steps"][0]
            .as_str()
            .map(|step| step.starts_with("script.check")),
        Some(true)
    );
}

/// Version 2: without a kind the list of kinds and no contract; with one, its
/// own contract and template.
#[test]
fn the_api_lists_the_kinds_then_answers_one() {
    let ask = |input: Value| {
        let (mut window, mut access) = (window(), FakeAccess::default());
        call(
            docked::<api::KindInput, _>(),
            &mut window,
            &mut access,
            input,
        )
        .expect("reads")
    };
    let index = ask(json!({}));
    let kinds: Vec<&Value> = (index["kinds"].as_array().expect("kinds").iter())
        .map(|one| &one["kind"])
        .collect();
    assert_eq!(kinds, ["indicator", "alarm", "strategy", "lock"]);
    assert_eq!(
        (&index["contract"], &index["template"]),
        (&Value::Null, &Value::Null)
    );
    assert!(index.to_string().len() < 1_000, "short: {index}");
    let calls = [
        ("indicator", "script.save", "declare const close"),
        ("alarm", "script.enable", "declare function alert"),
        ("strategy", "script.enable", "declare const position"),
        ("lock", "trade.lock.script.count", "declare function lock"),
    ];
    for (kind, next, name) in calls {
        let one = ask(json!({ "kind": kind }));
        let text = |field: &str| one[field].as_str().expect(field).to_owned();
        assert_eq!(one["kinds"][0]["kind"], kind);
        assert!(text("contract").contains(name), "{kind}");
        let written = if kind == "lock" {
            LOCK_TEMPLATE
        } else {
            template(kind)
        };
        assert_eq!(text("template"), written);
        let examples = if kind == "lock" {
            json!([{ "role": "lock", "source": ENTRY_RISK_LOCK }])
        } else {
            Value::Null
        };
        assert_eq!(one["examples"], examples, "{kind}");
        assert!(one["steps"].to_string().contains(next), "{kind}");
    }
}

/// What each call refuses before it touches a library or a chart.
#[test]
fn save_and_enable_refuse_what_they_cannot_take() {
    let source = "indicator('x');";
    let rows = [
        (
            "a Pine alarm",
            refusal::<SaveInput>(json!({"name": "x.pine", "source": source, "role": "alarm"})),
            NOT_JAVASCRIPT,
        ),
        (
            "a Pine indicator",
            refusal::<SaveInput>(json!({"name": "x.pine", "source": source, "role": "indicator"})),
            NOT_JAVASCRIPT,
        ),
        (
            "an alarm asked to attach",
            refusal::<SaveInput>(
                json!({"name": "x.js", "source": source, "role": "alarm", "attach": true}),
            ),
            "only an indicator attaches",
        ),
        (
            "a lock asked to attach",
            refusal::<SaveInput>(
                json!({"name": "x.js", "source": source, "role": "lock", "attach": true}),
            ),
            "watch a lock with trade.lock.script.watch",
        ),
        (
            "a window with no engine",
            refusal::<SaveInput>(json!({"name": "x.js", "source": source, "role": "alarm"})),
            "runs no JavaScript",
        ),
        (
            "a Pine script to arm",
            refusal::<EnableInput>(json!({"script": "renko_poc_flip.pine", "enabled": true})),
            NOT_JAVASCRIPT,
        ),
        (
            "a quiet of no bars",
            refusal::<EnableInput>(json!({
                "script": "x.js", "enabled": true, "repeat": {"kind": "quiet_bars", "bars": 0},
            })),
            "quiet takes",
        ),
        (
            "a script the library lacks",
            refusal::<EnableInput>(json!({"script": "missing.js", "enabled": true})),
            "missing.js is not in the script library",
        ),
    ];
    for (name, message, expected) in rows {
        assert!(message.contains(expected), "{name}: {message}");
    }
}

#[test]
fn a_check_without_an_engine_answers_the_error_and_rings_nothing() {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let input = json!({"source": "indicator('x');"});
    let checked =
        call(docked::<CheckInput, _>(), &mut window, &mut access, input).expect("a check answers");
    assert_eq!(checked["ok"], false);
    assert_eq!(checked["rings"], 0);
    let error = checked["errors"][0].as_str().expect("an error");
    assert!(
        error.starts_with("JS_ONLY: ") && error.contains(". Fix: "),
        "{error}"
    );
}

fn checked(source: &str) -> Value {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let input = json!({ "source": source });
    call(docked::<CheckInput, _>(), &mut window, &mut access, input).expect("a check answers")
}

#[test]
fn a_check_lists_the_syntax_error_on_its_line_before_the_run_s_own_errors() {
    let answer = checked("indicator(\"x\");\nconst a = 1;\nconst b = ;\n");
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["diagnostics"][0]["line"], 3);
    assert_eq!(answer["diagnostics"][0]["severity"], "error");
    let errors: Vec<&str> = (answer["errors"].as_array().expect("errors").iter())
        .filter_map(Value::as_str)
        .collect();
    assert!(errors[0].starts_with("JS_CHECK line 3: "), "{errors:?}");
    assert!(
        errors.last().expect("two").starts_with("JS_ONLY: "),
        "{errors:?}"
    );
}

#[test]
fn a_check_warns_of_a_misspelt_name_without_calling_it_an_error() {
    let answer = checked("plot(ta.emma(close, 9), \"x\");");
    assert_eq!(
        answer["diagnostics"][0]["message"],
        "unknown name `ta.emma`"
    );
    assert_eq!(answer["diagnostics"][0]["severity"], "warning");
    let errors = answer["errors"].as_array().expect("errors");
    assert_eq!(errors.len(), 1, "only the run's: {errors:?}");
}

#[test]
fn a_check_answers_the_first_findings_and_says_how_to_shorten_a_long_source() {
    let many = checked(&"nope;\n".repeat(150));
    let listed = many["diagnostics"].as_array().expect("diagnostics");
    assert_eq!(listed.len(), 100);
    let long = checked(&"é".repeat(40_000));
    let first = long["errors"][0].as_str().expect("an error");
    assert!(first.ends_with("Fix: shorten the script."), "{first}");
}

#[test]
fn disabling_a_script_nothing_armed_disarms_nothing() {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let input = json!({"script": "alarm.js", "enabled": false});
    let answer =
        call(docked::<EnableInput, _>(), &mut window, &mut access, input).expect("disables");
    assert_eq!(answer["enabled"], false);
    assert_eq!(answer["disarmed"], json!([]));
}

/// Each role lands in its library; a role its declaration contradicts is refused.
#[test]
fn a_save_keeps_each_role_in_its_library() {
    let scratch = crate::scratch::ScratchDir::new("script-save");
    let (mut window, mut access) = (js_window(&scratch), FakeAccess::default());
    let mut save = |name: &str, role: &str, source: &str, attach: bool| {
        let input = json!({"name": name, "source": source, "role": role, "attach": attach});
        call(docked::<SaveInput, _>(), &mut window, &mut access, input)
    };
    let indicator = save("line.js", "indicator", template("indicator"), true).expect("saves");
    assert_eq!(
        (
            indicator["library"].as_str(),
            indicator["attached"].as_bool()
        ),
        (Some("indicators"), Some(true))
    );
    let alarm = save("ring.js", "alarm", template("alarm"), false).expect("saves");
    assert_eq!(alarm["library"], "strategies");
    let strategy = save("trade.js", "strategy", template("strategy"), false).expect("saves");
    assert_eq!(strategy["library"], "strategies");
    let rows = [
        (
            "an alarm declaring strategy()",
            "x.js",
            "alarm",
            template("strategy"),
            "role strategy declares strategy()",
        ),
        (
            "a strategy declaring indicator()",
            "y.js",
            "strategy",
            template("alarm"),
            "role strategy declares strategy()",
        ),
        (
            "a name already taken",
            "ring.js",
            "alarm",
            template("alarm"),
            "already exists",
        ),
        (
            "a source that does not load",
            "z.js",
            "alarm",
            "indicator('x');\nconst = ;",
            "JS_SYNTAX line 2",
        ),
    ];
    for (row, name, role, source, needle) in rows {
        let message = save(name, role, source, false).expect_err(row).message;
        assert!(message.contains(needle), "{row}: {message}");
    }
    assert_eq!(
        window.indicators.written.len(),
        1,
        "only the indicator went to its library"
    );
    assert_eq!(window.indicators.added, ["line.js"]);
    for kept in ["ring.js", "trade.js"] {
        assert!(
            scratch.path().join(kept).is_file(),
            "{kept} is in the strategy library"
        );
    }
    assert!(
        !scratch.path().join("x.js").exists(),
        "a refused save writes nothing"
    );
}

/// A replacing save whose source does not load, or throws on a bar, is
/// refused with its line before anything is written, so the charts keep the
/// version they draw. With no bar loaded yet there is none to throw on, and
/// every role still saves.
#[test]
fn a_replacing_save_that_fails_is_refused_with_its_line_and_writes_nothing() {
    let scratch = crate::scratch::ScratchDir::new("script-save-throws");
    let throws = [
        ("indicator", "indicator('x');\nthrow boom;"),
        ("alarm", "indicator('x');\nthrow boom;"),
        ("strategy", "strategy(\"x\");\nthrow boom;"),
    ];
    let save = |window: &mut Window, role: &str, source: &str| {
        let input = json!({"name": "line.js", "source": source, "role": role, "replace": true});
        let mut access = FakeAccess::default();
        let answer = call(docked::<SaveInput, _>(), window, &mut access, input);
        answer.map_err(|error| error.message)
    };
    let mut window = js_window(&scratch);
    window.close_a_bar();
    let load = ("indicator", "indicator('x');\nconst = ;");
    for (role, source) in throws.into_iter().chain([load]) {
        let message = save(&mut window, role, source).expect_err(role);
        assert!(message.contains("line 2"), "{role}: {message}");
        assert!(window.indicators.written.is_empty(), "{role}");
        assert!(!scratch.path().join("line.js").exists(), "{role}");
        assert!(window.strategies.script_readings().is_empty(), "{role}");
    }
    let mut empty = js_window(&scratch);
    for (role, source) in throws {
        save(&mut empty, role, source).expect(role);
    }
}

/// The check answers what a lock declares and what it said to the samples, each
/// answer once; a fault that is not a fact left out is an error. Saving one
/// under another role is refused, and nothing is written.
#[test]
fn a_check_reads_a_lock_and_no_other_role_saves_one() {
    let scratch = crate::scratch::ScratchDir::new("script-lock");
    let (mut window, mut access) = (js_window(&scratch), FakeAccess::default());
    window.close_a_bar();
    let source = "lock(\"Ring\", { bars: { \"1m\": 5 } }, (ask) => {});";
    let input = json!({ "source": source });
    let checked = call(docked::<CheckInput, _>(), &mut window, &mut access, input).expect("checks");
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["title"], "Ring");
    assert_eq!(checked["declared"], "lock");
    assert_eq!(checked["reads"], json!([{"timeframe": "1m", "bars": 5}]));
    assert_eq!(checked["bars"], 0);
    let answers = checked["answers"].as_array().expect("answers");
    let said: Vec<_> = answers.iter().map(|one| &one["answer"]).collect();
    assert_eq!(
        said[..2],
        [&json!("refuse: buy"), &json!("refuse: sell")],
        "{checked}"
    );
    assert_eq!(answers[0]["questions"][0], "buy entry, flat");
    assert_eq!((said.len(), &checked["unchecked"]), (3, &json!(["price"])));
    let summary = checked["summary"].as_str().expect("a summary");
    assert!(
        summary.contains("stops when these are not known: price"),
        "{summary}"
    );
    let input = json!({ "source": format!("{source}\n// boom") });
    let faulty = call(docked::<CheckInput, _>(), &mut window, &mut access, input).expect("checks");
    assert_eq!(faulty["ok"], false, "{faulty}");
    let errors = faulty["errors"].as_array().expect("errors");
    let error = errors.last().and_then(Value::as_str).expect("an error");
    assert!(
        error.starts_with("JS_THROWN line 2: script threw: boom"),
        "{error}"
    );
    for role in ["indicator", "alarm", "strategy"] {
        let input = json!({"name": "x.js", "source": source, "role": role});
        let refused = call(docked::<SaveInput, _>(), &mut window, &mut access, input);
        let message = refused.expect_err(role).message;
        assert!(message.starts_with("JS_LOCK: "), "{role}: {message}");
    }
    assert!(window.indicators.written.is_empty());
}

/// A save asks a lock what the check does: one that faults is refused with its
/// line and writes nothing, one that never speaks is kept with a warning that
/// names it, and none is armed.
#[test]
fn a_lock_is_saved_after_the_sample_questions_and_armed_nowhere() {
    let scratch = crate::scratch::ScratchDir::new("script-save-lock");
    let (mut window, mut access) = (js_window(&scratch), FakeAccess::default());
    let source = "lock(\"Ring\", { bars: { \"1m\": 5 } }, (ask) => {});";
    let mut save = |name: &str, source: &str| {
        let input = json!({"name": name, "source": source, "role": "lock"});
        call(docked::<SaveInput, _>(), &mut window, &mut access, input)
    };
    let rows = [
        (format!("{source}\n// boom"), "JS_THROWN line 2"),
        ("lock(\"Ring\");\nconst = ;".to_owned(), "JS_SYNTAX line 2"),
        ("indicator(\"x\");".to_owned(), "opens with indicator()"),
    ];
    for (faulty, says) in rows {
        let message = save("bad.js", &faulty).expect_err(says).message;
        assert!(
            message.contains(says) && message.contains(". Fix: "),
            "{message}"
        );
        assert!(!scratch.path().join("bad.js").exists(), "{says}");
    }
    let saved = save("ring.js", source).expect("saves");
    assert_eq!(
        (&saved["library"], &saved["title"]),
        (&json!("strategies"), &json!("Ring"))
    );
    let summary = |saved: &Value| saved["summary"].as_str().expect("a summary").to_owned();
    assert!(!summary(&saved).contains("WARNING"), "{saved}");
    let unchecked = "stops when these are not known: price";
    assert!(summary(&saved).contains(unchecked), "{saved}");
    let kept = std::fs::read_to_string(scratch.path().join("ring.js")).expect("kept");
    assert_eq!(kept, source);
    let taken = save("ring.js", source).expect_err("taken").message;
    assert!(taken.contains("already exists"), "{taken}");
    let mute = save("mute.js", &format!("{source}\n// mute")).expect("saves");
    assert!(
        summary(&mute).contains("WARNING: \"Ring\" said nothing to any of them"),
        "{mute}"
    );
    assert!(window.strategies.script_readings().is_empty());
    assert!(window.indicators.written.is_empty());
}

/// A save checks a slow source only as far as its cap, so one that throws
/// later is still written; `script.check` runs every bar and names the line.
#[test]
fn a_slow_source_saves_and_only_the_asked_for_check_reaches_its_late_throw() {
    let scratch = crate::scratch::ScratchDir::new("script-save-slow");
    let (mut window, mut access) = (js_window(&scratch), FakeAccess::default());
    window.close_a_bar();
    for agg_id in 3..60 {
        window.print(agg_id);
    }
    let source = "indicator('x');\ncrawl;";
    let input = json!({"name": "slow.js", "source": source, "role": "indicator"});
    call(docked::<SaveInput, _>(), &mut window, &mut access, input).expect("saves");
    assert_eq!(window.indicators.written.len(), 1);
    let input = json!({"source": source});
    let checked = call(docked::<CheckInput, _>(), &mut window, &mut access, input).expect("runs");
    let error = checked["errors"][0].as_str().expect("an error");
    assert!(error.starts_with("JS_THROWN line 2"), "{error}");
}

/// Enabling with no side arms one instance per side under the asked rule;
/// disabling removes every instance of that script.
#[test]
fn enable_arms_each_side_under_its_rule_and_disable_removes_them() {
    let scratch = crate::scratch::ScratchDir::new("script-enable");
    let (mut window, mut access) = (js_window(&scratch), FakeAccess::default());
    let input = json!({"name": "ring.js", "source": template("alarm"), "role": "alarm"});
    call(docked::<SaveInput, _>(), &mut window, &mut access, input).expect("saves");
    let input =
        json!({"script": "ring.js", "enabled": true, "repeat": {"kind": "quiet_bars", "bars": 3}});
    let armed = call(docked::<EnableInput, _>(), &mut window, &mut access, input).expect("arms");
    let sides: Vec<&Value> = (armed["armed"].as_array().expect("armed").iter())
        .map(|strategy| &strategy["side"])
        .collect();
    assert_eq!(sides, [&json!("buy"), &json!("sell")]);
    let rules: Vec<_> = (window.strategies.script_readings().iter())
        .map(|reading| (reading.script.clone(), reading.repeat))
        .collect();
    let quiet = RepeatPolicy::QuietBars { bars: 3 };
    assert_eq!(
        rules,
        [("ring.js".to_owned(), quiet), ("ring.js".to_owned(), quiet)]
    );
    let input = json!({"script": "ring.js", "enabled": false});
    let off = call(docked::<EnableInput, _>(), &mut window, &mut access, input).expect("disarms");
    assert_eq!(off["disarmed"].as_array().map(Vec::len), Some(2));
    assert!(
        window.strategies.script_readings().is_empty(),
        "nothing left armed"
    );
}

/// Plot statistics cross the wire as decimal strings, never floats.
#[test]
fn plot_statistics_answer_decimal_strings() {
    let plot = PlotStats {
        title: "SMA".into(),
        drawn: 2,
        min: Some(125_430.5),
        max: Some(0.1 + 0.2),
        last: None,
    };
    let summary = serde_json::to_value(PlotSummary::from(plot)).expect("encodes");
    assert_eq!(
        (&summary["min"], &summary["max"], &summary["last"]),
        (&json!("125430.5"), &json!("0.3"), &Value::Null)
    );
}

/// The script panel saves by hand: a replay must not write the file again.
#[test]
fn a_save_by_hand_stays_off_a_replays_trace() {
    use quantick_control_host::actions::ReplayTrace;
    let spec = <SaveInput as Call<Window>>::SPEC;
    assert_eq!(spec.replay, ReplayTrace::AgentsOnly);
}
