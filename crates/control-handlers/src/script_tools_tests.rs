use super::*;
use crate::script_strategy::tests::{Window, call, window};
use crate::strategy_desk::tests::docked;
use crate::test_support::FakeAccess;
use serde_json::{Value, json};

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

/// What each call refuses before it touches a library or a chart.
#[test]
fn save_and_enable_refuse_what_they_cannot_take() {
    let source = "indicator('x');";
    let rows = [
        (
            "a Pine name",
            refusal::<SaveInput>(json!({"name": "x.pine", "source": source, "role": "alarm"})),
            "Pine is only for importing",
        ),
        (
            "an alarm asked to attach",
            refusal::<SaveInput>(
                json!({"name": "x.js", "source": source, "role": "alarm", "attach": true}),
            ),
            "only an indicator attaches",
        ),
        (
            "a window with no engine",
            refusal::<SaveInput>(json!({"name": "x.js", "source": source, "role": "alarm"})),
            "runs no JavaScript",
        ),
        (
            "a Pine script to arm",
            refusal::<EnableInput>(json!({"script": "renko_poc_flip.pine", "enabled": true})),
            "Pine is only for importing",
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

#[test]
fn disabling_a_script_nothing_armed_disarms_nothing() {
    let (mut window, mut access) = (window(), FakeAccess::default());
    let input = json!({"script": "alarm.js", "enabled": false});
    let answer =
        call(docked::<EnableInput, _>(), &mut window, &mut access, input).expect("disables");
    assert_eq!(answer["enabled"], false);
    assert_eq!(answer["disarmed"], json!([]));
}
