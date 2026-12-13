//! Temporary identity pin for the preset-field table refactor: every edit's
//! effect on the form, against a snapshot written by the code before it.
use super::*;

const SNAPSHOT: &str = "src/strategy_popup/tests/identity.snap";

/// The one part rewritten across the refactor: a step as the old intents.
fn field(step: &str, value: &str) -> Field {
    let on = value == "on";
    let count = || value.parse::<u32>().unwrap();
    let text = |field| Field::Text(field, value.to_owned());
    match step {
        "side" => Field::Side(on),
        "quantity" => text(TextField::Quantity),
        "min_factor" => text(TextField::MinFactor),
        "max_factor" => text(TextField::MaxFactor),
        "min_range" => text(TextField::MinRange),
        "tp_mult" => text(TextField::TpMult),
        "sl_mult" => text(TextField::SlMult),
        "window" => Field::Window(count()),
        "rearm" => Field::Rearm(on),
        "on_break" => Field::OnBreak(on),
        "alarm" => Field::Alarm(on),
        "alarm_when" => Field::AlarmWhen(on),
        "alarm_share" => Field::AlarmShare(count()),
        "alarm_repeat" => Field::AlarmRepeat(on),
        "alarm_cooldown" => Field::AlarmCooldown(count()),
        "alarm_sound" => Field::AlarmSound(AlertSound::from_token(value).unwrap()),
        "alarm_cut" => Field::AlarmCut(on),
        "alarm_seconds" => Field::AlarmSeconds(count()),
        "alarm_only" => Field::AlarmOnly(on),
        other => panic!("no step {other}"),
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
