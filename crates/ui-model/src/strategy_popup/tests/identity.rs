//! Temporary identity pin for the preset-field table refactor: every edit's
//! effect on the form, against a snapshot written by the code before it.
use super::*;

const SNAPSHOT: &str = "src/strategy_popup/tests/identity.snap";

/// The one part rewritten across the refactor: a step as the old intents.
fn field(step: &'static str, value: &str) -> Field {
    let on = value == "on";
    match step {
        "alarm" => Field::Alarm(on),
        "alarm_when" => Field::AlarmWhen(on),
        "alarm_cut" => Field::AlarmCut(on),
        "side" | "rearm" | "on_break" | "alarm_repeat" | "alarm_only" => Field::Switch(step, on),
        "alarm_share" => Field::Text("alarm_share_percent", value.into()),
        "alarm_cooldown" => Field::Text("alarm_cooldown_secs", value.into()),
        "alarm_seconds" => Field::Text("alarm_play_secs", value.into()),
        _ => Field::Text(step, value.into()),
    }
}

const STEPS: &[(&str, &str)] = &[
    ("side", "off"),
    ("side", "on"),
    ("quantity", "abc"),
    ("quantity", " 3 "),
    ("min_factor", "0"),
    ("max_factor", "9.75"),
    ("min_range", ""),
    ("tp_mult", "-1"),
    ("sl_mult", "2.5"),
    ("window", "0"),
    ("window", "501"),
    ("rearm", "on"),
    ("rearm", "off"),
    ("on_break", "on"),
    ("on_break", "off"),
    ("on_break", "on"),
    ("alarm_only", "on"),
    ("alarm", "on"),
    ("alarm_only", "on"),
    ("alarm", "off"),
    ("alarm", "on"),
    ("alarm_when", "on"),
    ("shares", "on"),
    ("alarm_when", "on"),
    ("alarm_share", "0"),
    ("alarm_share", "101"),
    ("alarm_when", "off"),
    ("alarm_repeat", "on"),
    ("alarm_cooldown", "0"),
    ("alarm_repeat", "off"),
    ("alarm_sound", "information"),
    ("alarm_cut", "on"),
    ("alarm_seconds", "601"),
    ("alarm_cut", "off"),
    ("alarm_seconds", "4"),
    ("shares", "off"),
    ("alarm_when", "on"),
];

#[test]
fn every_edit_moves_the_form_as_before_the_table() {
    let mut state = opened();
    let mut rendered = String::new();
    for (step, value) in STEPS {
        if *step == "shares" {
            state.shares_available = *value == "on";
        } else {
            update(&mut state, Intent::Edit(field(step, value)));
        }
        let form = &state.popup().unwrap().form;
        rendered += &format!("{step}={value:?} -> {form:?}\n");
    }
    if std::env::var_os("QUANTICK_WRITE_IDENTITY").is_some() {
        std::fs::write(SNAPSHOT, &rendered).unwrap();
    }
    let expected = std::fs::read_to_string(SNAPSHOT)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(rendered, expected);
}
