//! Temporary identity pin for the preset-field table refactor: every field's
//! edge values through `to_kernel`, and the saved file, against a snapshot
//! written by the code before the table.
use super::*;

const SNAPSHOT: &str = "src/presets_identity.snap";

fn alarmed(when: &str, repeat: &str) -> StoredPreset {
    let mut preset = StoredPreset::starting_point(Side::Sell);
    preset.alarm = true;
    preset.alarm_when = when.into();
    preset.alarm_repeat = repeat.into();
    preset
}

fn edits() -> Vec<(&'static str, Vec<String>)> {
    let numbers = [
        "",
        "abc",
        "-1",
        "-0",
        "0",
        "0.0",
        "0.0001",
        "1",
        "1.50",
        " 2",
        "1e3",
        "2.5 ",
        "79228162514264337593543950335",
        "+3",
    ];
    let numbers: Vec<String> = numbers.iter().map(|text| (*text).to_owned()).collect();
    let counts: Vec<String> = [
        "0", "1", "20", "70", "100", "101", "500", "501", "3600", "3601",
    ]
    .iter()
    .map(|text| (*text).to_owned())
    .collect();
    let words = |list: &[&str]| list.iter().map(|text| (*text).to_owned()).collect();
    vec![
        ("trigger", words(&["force_bar", "bei", ""])),
        ("side", words(&["buy", "sell", "Buy", ""])),
        ("quantity", numbers.clone()),
        ("min_factor", numbers.clone()),
        ("max_factor", numbers.clone()),
        ("min_range", numbers.clone()),
        ("tp_mult", numbers.clone()),
        ("sl_mult", numbers),
        ("window", counts.clone()),
        ("rearm", words(&["one_shot", "auto", "Auto", ""])),
        ("on_break", words(&["ignore", "retest_limit", "retest", ""])),
        ("alarm", words(&["true", "false"])),
        ("alarm_when", words(&["on_close", "share", "close", ""])),
        ("alarm_share_percent", counts.clone()),
        (
            "alarm_repeat",
            words(&["once_per_bar", "cooldown", "every", ""]),
        ),
        ("alarm_cooldown_secs", counts.clone()),
        ("alarm_sound", words(&["beep", "information", "nope", ""])),
        ("alarm_play_secs", {
            let mut list = counts;
            list.push("none".into());
            list
        }),
        ("alarm_only", words(&["true", "false"])),
    ]
}

fn apply(preset: &mut StoredPreset, key: &str, value: &str) {
    let count = || value.parse::<u32>().unwrap();
    match key {
        "trigger" => preset.trigger = value.into(),
        "side" => preset.side = value.into(),
        "quantity" => preset.quantity = value.into(),
        "min_factor" => preset.min_factor = value.into(),
        "max_factor" => preset.max_factor = value.into(),
        "min_range" => preset.min_range = value.into(),
        "tp_mult" => preset.tp_mult = value.into(),
        "sl_mult" => preset.sl_mult = value.into(),
        "window" => preset.window = count(),
        "rearm" => preset.rearm = value.into(),
        "on_break" => preset.on_break = value.into(),
        "alarm" => preset.alarm = value == "true",
        "alarm_when" => preset.alarm_when = value.into(),
        "alarm_share_percent" => preset.alarm_share_percent = count(),
        "alarm_repeat" => preset.alarm_repeat = value.into(),
        "alarm_cooldown_secs" => preset.alarm_cooldown_secs = count(),
        "alarm_sound" => preset.alarm_sound = value.into(),
        "alarm_play_secs" => preset.alarm_play_secs = (value != "none").then(count),
        "alarm_only" => preset.alarm_only = value == "true",
        other => panic!("no field {other}"),
    }
}

fn render() -> String {
    let bases = [
        ("plain", StoredPreset::starting_point(Side::Buy)),
        ("close_once", alarmed("on_close", "once_per_bar")),
        ("share_cool", alarmed("share", "cooldown")),
    ];
    let mut out = String::new();
    for (name, base) in &bases {
        out += &format!("{name} base -> {:?}\n", base.to_kernel());
        for (key, values) in edits() {
            for value in values {
                let mut preset = base.clone();
                apply(&mut preset, key, &value);
                out += &format!("{name} {key}={value:?} -> {:?}\n", preset.to_kernel());
            }
        }
    }
    let mut cut = alarmed("share", "cooldown");
    cut.alarm_play_secs = Some(7);
    cut.min_body = Some("40".into());
    let mut presets = BTreeMap::new();
    presets.insert("plain".to_owned(), StoredPreset::starting_point(Side::Buy));
    presets.insert("cut".to_owned(), cut);
    let file = StoreFile {
        version: STORE_FORMAT_VERSION,
        presets,
    };
    out += &toml::to_string_pretty(&file).unwrap();
    out
}

#[test]
fn every_field_reads_as_the_code_before_the_table() {
    let rendered = render();
    if std::env::var_os("QUANTICK_WRITE_IDENTITY").is_some() {
        std::fs::write(SNAPSHOT, &rendered).unwrap();
    }
    let expected = std::fs::read_to_string(SNAPSHOT)
        .unwrap()
        .replace("\r\n", "\n");
    for (line, (got, want)) in rendered.lines().zip(expected.lines()).enumerate() {
        assert_eq!(got, want, "line {}", line + 1);
    }
    assert_eq!(rendered.lines().count(), expected.lines().count());
}
