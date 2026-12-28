use super::*;
use quantick_engine::Side;

/// An alarmed preset whose every judged field is read: share timing and a
/// cooldown, so no row is skipped.
fn judged_whole() -> StoredPreset {
    let mut preset = StoredPreset::starting_point(Side::Sell);
    preset.alarm = true;
    preset.alarm_when = "share".into();
    preset.alarm_repeat = "cooldown".into();
    preset
}

/// Each field's edges: what it accepts and what voids the preset.
#[test]
fn every_field_accepts_its_range_and_refuses_the_rest() {
    #[rustfmt::skip]
    let rows: [(&str, &[&str], &[&str]); 18] = [
        ("side", &["buy", "sell"], &["Buy", ""]),
        ("quantity", &["0.0001", "1.50", "+3", "1e3"], &["0", "-1", "abc", " 2", ""]),
        ("min_factor", &["0.0001"], &["0", "-0", "x"]),
        ("max_factor", &["2.5"], &["0.0", ""]),
        ("min_range", &["0", "-0", "100"], &["-1", "2.5 "]),
        ("tp_mult", &["-1", "0", "79228162514264337593543950335"], &["", "abc"]),
        ("sl_mult", &["-1", "0", "2.5"], &["", "x"]),
        ("window", &["1", "500"], &["0", "501"]),
        ("rearm", &["one_shot", "auto"], &["Auto", ""]),
        ("on_break", &["ignore", "retest_limit"], &["retest"]),
        ("alarm", &["true", "false"], &[]),
        ("alarm_when", &["on_close", "share"], &["close"]),
        ("alarm_share_percent", &["1", "100"], &["0", "101"]),
        ("alarm_repeat", &["once_per_bar", "cooldown"], &["every"]),
        ("alarm_cooldown_secs", &["1", "3600"], &["0", "3601"]),
        ("alarm_sound", &["beep", "information"], &["nope", ""]),
        ("alarm_play_secs", &["", "1", "600"], &["0", "601"]),
        ("alarm_only", &["true", "false"], &[]),
    ];
    let keys: Vec<&str> = rows.iter().map(|(key, ..)| *key).collect();
    let table: Vec<&str> = PRESET_FIELDS.iter().map(|field| field.key).collect();
    assert_eq!(keys, table, "one row per table field, in order");
    for (key, accepted, refused) in rows {
        let field = PresetField::by_key(key).expect(key);
        for typed in accepted {
            let mut preset = judged_whole();
            field.write(&mut preset, typed);
            assert_eq!(field.text(&preset), *typed, "{key}={typed:?} reads back");
            assert!(field.holds(&preset), "{key}={typed:?} is accepted");
            assert!(preset.to_kernel().is_some(), "{key}={typed:?} arms");
        }
        for typed in refused {
            let mut preset = judged_whole();
            field.write(&mut preset, typed);
            assert_eq!(
                field.text(&preset),
                *typed,
                "{key}={typed:?} is kept as typed"
            );
            assert!(!field.holds(&preset), "{key}={typed:?} is refused");
            assert!(
                preset.to_kernel().is_none(),
                "{key}={typed:?} voids the preset"
            );
        }
    }
    let mut preset = judged_whole();
    PresetField::by_key("window")
        .unwrap()
        .write(&mut preset, "x");
    assert_eq!(
        preset.window, 20,
        "a count that does not read is not written"
    );
}

/// An alarm setting is judged only while the alarm, and its own mode, is on.
#[test]
fn an_alarm_setting_is_judged_only_while_it_is_read() {
    let mut preset = StoredPreset::starting_point(Side::Buy);
    preset.alarm_when = "close".into();
    preset.alarm_sound = "nope".into();
    preset.alarm_play_secs = Some(0);
    assert!(preset.to_kernel().is_some(), "the alarm is off");
    let mut preset = judged_whole();
    preset.alarm_when = "on_close".into();
    preset.alarm_share_percent = 0;
    preset.alarm_repeat = "once_per_bar".into();
    preset.alarm_cooldown_secs = 0;
    assert!(
        preset.to_kernel().is_some(),
        "share and cooldown are not read"
    );
}

#[test]
fn a_two_way_field_switches_between_its_tokens() {
    let mut preset = StoredPreset::starting_point(Side::Buy);
    let field = PresetField::by_key("on_break").unwrap();
    assert!(!field.is_on(&preset));
    field.switch(&mut preset, true);
    assert_eq!(preset.on_break, "retest_limit");
    assert!(preset.is_on("on_break"));
    assert_eq!(field.range(), None);
    assert_eq!(
        PresetField::by_key("window").unwrap().range(),
        Some(1..=500)
    );
}

/// Each two-way field compiles to its kernel choice, both ways.
#[test]
fn each_switch_compiles_to_its_kernel_choice() {
    use crate::sound::PlayLength;
    use crate::{AlarmWhen, BreakPolicy, Execution, Rearm, RepeatPolicy};
    let mut preset = judged_whole();
    preset.alarm_play_secs = None;
    for key in ["side", "rearm", "on_break", "alarm_only"] {
        PresetField::by_key(key).unwrap().switch(&mut preset, true);
    }
    let on = preset.to_kernel().expect("every switch on compiles");
    let alarm = on.alarm.expect("the alarm is on");
    assert_eq!(
        (
            on.params.side,
            on.params.rearm,
            on.params.on_break,
            on.params.execution
        ),
        (
            Side::Buy,
            Rearm::Auto,
            BreakPolicy::RetestLimit,
            Execution::AlarmOnly
        )
    );
    assert_eq!(alarm.params.when, AlarmWhen::at_share(Decimal::new(70, 2)));
    assert_eq!(
        alarm.params.repeat,
        RepeatPolicy::Cooldown { millis: 30_000 }
    );
    assert_eq!(alarm.cue.length, PlayLength::Whole, "no cut plays whole");
    for key in [
        "side",
        "rearm",
        "on_break",
        "alarm_when",
        "alarm_repeat",
        "alarm_only",
    ] {
        PresetField::by_key(key).unwrap().switch(&mut preset, false);
    }
    let off = preset.to_kernel().expect("every switch off compiles");
    let alarm = off.alarm.expect("the alarm is on");
    assert_eq!(
        (
            off.params.side,
            off.params.rearm,
            off.params.on_break,
            off.params.execution
        ),
        (
            Side::Sell,
            Rearm::OneShot,
            BreakPolicy::Ignore,
            Execution::Paper
        )
    );
    assert_eq!(
        (alarm.params.when, alarm.params.repeat),
        (AlarmWhen::OnClose, RepeatPolicy::OncePerBar)
    );
}
