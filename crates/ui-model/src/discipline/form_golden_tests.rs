//! The rules form pinned as a golden transcript: every preset's rows, in
//! the window's order with each number as drafted, each switch, and the
//! message for every number typed wrong alone and in pairs. Written before
//! the form read its numbers from the lock's table, so a change to a row, a
//! label, a text or which typo is named first shows here.

use quantick_paper::trading_lock::{LockMode, LockRule, LockRules, Preset, RULE_FIELDS};

use super::*;

const GOLDEN: &str = include_str!("fixtures/form.golden.txt");

fn sentence(form: &mut RulesForm) -> String {
    let mut out = String::new();
    for row in form.rows() {
        out.push_str(&format!("{:?} on={}:", row.rule, row.enabled));
        for part in row.parts {
            match *part {
                Part::Words(words) => out.push_str(&format!(" {words}")),
                Part::Number(field) => out.push_str(&format!(" [{}]", form.text_mut(field))),
                Part::Basis => out.push_str(" <basis>"),
            }
        }
        out.push_str(&format!(" | {}\n", row.hint));
    }
    out
}

fn numbers(form: &RulesForm) -> Vec<Part> {
    form.rows()
        .iter()
        .flat_map(|row| row.parts.iter().copied())
        .filter(|part| matches!(part, Part::Number(_)))
        .collect()
}

fn type_in(form: &mut RulesForm, part: Part, text: &str) {
    if let Part::Number(field) = part {
        *form.text_mut(field) = text.to_owned();
    }
}

fn read(form: &RulesForm) -> String {
    match form.rules() {
        Ok(rules) => format!("Ok of={:?} {rules:?}", Preset::of(&rules)),
        Err(error) => format!("Err {error}"),
    }
}

fn transcript() -> String {
    let mut out = String::new();
    for preset in Preset::ALL {
        for mode in [LockMode::Refuse, LockMode::Warn] {
            let mut form = RulesForm::new(&preset.rules(mode));
            out.push_str(&format!(
                "# {} {mode:?} preset={:?}\n",
                preset.label(),
                form.preset()
            ));
            out.push_str(&sentence(&mut form));
            out.push_str(&format!("{}\n", read(&form)));
        }
    }
    let standard = Preset::Standard.rules(LockMode::Refuse);
    out.push_str("# switches\n");
    let rules = [
        LockRule::MaxSize,
        LockRule::DailyLoss,
        LockRule::Pause,
        LockRule::Stop,
        LockRule::StopBudget,
        LockRule::AutoFlatten,
    ];
    for rule in rules {
        for on in [false, true] {
            let mut form = RulesForm::new(&if on {
                LockRules::default()
            } else {
                standard.clone()
            });
            form.error = Some("stale".to_owned());
            form.set_enabled(rule, on);
            out.push_str(&format!(
                "{rule:?}={on} error={:?} {}\n",
                form.error,
                read(&form)
            ));
        }
    }
    out.push_str("# typed\n");
    let form = RulesForm::new(&standard);
    let parts = numbers(&form);
    let typed = [" 3 ", "", "x", "-1", "0", "1.5", "+2", "1e3", "4294967296"];
    for (index, part) in parts.iter().enumerate() {
        for text in typed {
            let mut form = form.clone();
            type_in(&mut form, *part, text);
            out.push_str(&format!("#{index} {text:?}: {}\n", read(&form)));
        }
    }
    out.push_str("# typo pairs\n");
    for (first, one) in parts.iter().enumerate() {
        for (second, other) in parts.iter().enumerate().skip(first + 1) {
            let mut form = form.clone();
            type_in(&mut form, *one, "x");
            type_in(&mut form, *other, "y");
            out.push_str(&format!("#{first}+#{second}: {}\n", read(&form)));
        }
    }
    out
}

#[test]
fn every_preset_row_switch_and_typo_matches_the_golden_transcript() {
    let actual = transcript();
    if std::env::var_os("QUANTICK_BLESS").is_some() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/discipline/fixtures/form.golden.txt"
        );
        std::fs::write(path, &actual).expect("golden written");
        return;
    }
    for (line, (want, got)) in GOLDEN.lines().zip(actual.lines()).enumerate() {
        assert_eq!(got, want, "golden line {}", line + 1);
    }
    assert_eq!(actual.lines().count(), GOLDEN.lines().count(), "line count");
}

#[test]
fn the_window_places_every_rule_number_once() {
    let form = RulesForm::new(&LockRules::default());
    let mut placed: Vec<&str> = numbers(&form)
        .into_iter()
        .filter_map(|part| match part {
            Part::Number(key) => Some(key),
            _ => None,
        })
        .collect();
    placed.sort_unstable();
    let mut table: Vec<&str> = RULE_FIELDS.iter().map(|field| field.key).collect();
    table.sort_unstable();
    assert_eq!(placed, table, "each table number has one place in a row");
}
