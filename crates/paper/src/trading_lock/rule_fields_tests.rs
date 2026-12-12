//! Today's rule numbers pinned as a golden transcript: every preset in both
//! modes as the rules file saves it, and a set of edits (each number at its
//! edges, error pairs, switches and bases) through `validate` and through
//! `loosens` against every preset and today's rules with one rule off. The
//! transcript was written before the numbers moved into one table, so any
//! change to a value, a message, its precedence or a loosen decision shows
//! here.

use super::*;

const GOLDEN: &str = include_str!("fixtures/rule_fields.golden.txt");

/// One edit of the Standard profile.
type Edit = (&'static str, fn(&mut LockRules));

fn dec(value: &str) -> Decimal {
    value.parse().expect("a decimal")
}

/// The rules each edit is read against: every preset in both modes, the
/// Standard profile with each rule off, and with the auto-flatten off.
fn bases() -> Vec<(String, LockRules)> {
    let mut bases = Vec::new();
    for preset in Preset::ALL {
        for mode in [LockMode::Refuse, LockMode::Warn] {
            bases.push((format!("{}/{mode:?}", preset.label()), preset.rules(mode)));
        }
    }
    let off: [Edit; 5] = [
        ("size off", |r| r.max_size.enabled = false),
        ("loss off", |r| r.daily_loss.enabled = false),
        ("pause off", |r| r.pause.enabled = false),
        ("stop off", |r| r.stop.enabled = false),
        ("flatten off", |r| r.auto_flatten.enabled = false),
    ];
    for (name, edit) in off {
        let mut rules = Preset::Standard.rules(LockMode::Refuse);
        edit(&mut rules);
        bases.push((format!("Standard {name}"), rules));
    }
    bases
}

/// Every number at its edges, one at a time.
fn number_edits() -> Vec<(String, LockRules)> {
    type Set = fn(&mut LockRules, Decimal);
    let decimals: [(&str, Set); 6] = [
        ("contracts", |r, v| r.max_size.contracts = v),
        ("limit", |r, v| r.daily_loss.limit_points = v),
        ("margin", |r, v| r.daily_loss.contract_margin_points = v),
        ("final", |r, v| r.daily_loss.final_contract_points = v),
        ("stop", |r, v| r.stop.max_points_per_contract = v),
        ("overshoot", |r, v| r.auto_flatten.overshoot_points = v),
    ];
    let values = [
        "-1", "0", "0.5", "1", "1.50", "2", "3", "99", "100", "101", "249", "250", "251", "499",
        "500", "501", "999", "1000", "1001", "100000",
    ];
    let mut edits = Vec::new();
    for (name, set) in decimals {
        for value in values {
            let mut rules = Preset::Standard.rules(LockMode::Refuse);
            set(&mut rules, dec(value));
            edits.push((format!("{name}={value}"), rules));
        }
    }
    type Count = fn(&mut LockRules, u32);
    let counts: [(&str, Count); 2] = [
        ("after_losses", |r, v| r.pause.after_losses = v),
        ("minutes", |r, v| r.pause.minutes = v),
    ];
    for (name, set) in counts {
        for value in [0, 1, 2, 3, 9, 10, 11, 30, u32::MAX] {
            let mut rules = Preset::Standard.rules(LockMode::Refuse);
            set(&mut rules, value);
            edits.push((format!("{name}={value}"), rules));
        }
    }
    edits
}

/// One way each number can be wrong; every pair of them shows which the
/// trader is told first.
const BAD: [Edit; 9] = [
    ("contracts=0", |r| r.max_size.contracts = Decimal::ZERO),
    ("limit=-5", |r| {
        r.daily_loss.limit_points = Decimal::from(-5)
    }),
    ("margin=0", |r| {
        r.daily_loss.contract_margin_points = Decimal::ZERO
    }),
    ("final=0", |r| {
        r.daily_loss.final_contract_points = Decimal::ZERO
    }),
    ("final=300", |r| {
        r.daily_loss.final_contract_points = Decimal::from(300)
    }),
    ("stop=0", |r| r.stop.max_points_per_contract = Decimal::ZERO),
    ("overshoot=-1", |r| {
        r.auto_flatten.overshoot_points = Decimal::NEGATIVE_ONE
    }),
    ("after_losses=0", |r| r.pause.after_losses = 0),
    ("minutes=0", |r| r.pause.minutes = 0),
];

const SWITCHES: [Edit; 12] = [
    ("mode warn", |r| r.mode = LockMode::Warn),
    ("size off", |r| r.max_size.enabled = false),
    ("loss off", |r| r.daily_loss.enabled = false),
    ("pause off", |r| r.pause.enabled = false),
    ("stop off", |r| r.stop.enabled = false),
    ("flatten off", |r| r.auto_flatten.enabled = false),
    ("basis gross", |r| r.daily_loss.basis = LossBasis::Gross),
    ("basis peak", |r| r.daily_loss.basis = LossBasis::Peak),
    ("all off", |r| *r = LockRules::default()),
    ("off but numbers bad", |r| {
        *r = LockRules::default();
        r.stop.max_points_per_contract = Decimal::ZERO;
    }),
    ("loss off, overshoot up", |r| {
        r.daily_loss.enabled = false;
        r.auto_flatten.overshoot_points = Decimal::from(200);
    }),
    ("flatten off, overshoot down", |r| {
        r.auto_flatten.enabled = false;
        r.auto_flatten.overshoot_points = Decimal::ZERO;
    }),
];

fn edits() -> Vec<(String, LockRules)> {
    let mut edits = number_edits();
    for (index, (first, one)) in BAD.iter().enumerate() {
        for (second, other) in &BAD[index + 1..] {
            let mut rules = Preset::Standard.rules(LockMode::Refuse);
            one(&mut rules);
            other(&mut rules);
            edits.push((format!("{first} + {second}"), rules));
        }
    }
    for (name, edit) in SWITCHES {
        let mut rules = Preset::Standard.rules(LockMode::Refuse);
        edit(&mut rules);
        edits.push((name.to_owned(), rules));
    }
    edits
}

fn transcript() -> String {
    let mut out = String::new();
    out.push_str("# defaults\n");
    out.push_str(&toml::to_string(&LockRules::default()).expect("saves"));
    for preset in Preset::ALL {
        for mode in [LockMode::Refuse, LockMode::Warn] {
            let rules = preset.rules(mode);
            out.push_str(&format!(
                "# preset {} {mode:?}: {} | of={:?} any_on={} valid={:?}\n",
                preset.label(),
                preset.summary(),
                Preset::of(&rules),
                rules.any_on(),
                rules.validate().map_err(|error| error.to_string()),
            ));
            out.push_str(&toml::to_string(&rules).expect("saves"));
        }
    }
    let bases = bases();
    out.push_str("# loosens columns: edit-loosens-base / base-loosens-edit per base\n");
    for (name, _) in &bases {
        out.push_str(&format!("#   {name}\n"));
    }
    for (name, rules) in edits() {
        let loosens: String = bases
            .iter()
            .map(|(_, base)| u8::from(rules.loosens(base)).to_string())
            .collect();
        let tightens: String = bases
            .iter()
            .map(|(_, base)| u8::from(base.loosens(&rules)).to_string())
            .collect();
        out.push_str(&format!(
            "{name}: {:?} of={:?} any_on={} loosens={loosens} back={tightens}\n",
            rules.validate().map_err(|error| error.to_string()),
            Preset::of(&rules),
            rules.any_on(),
        ));
    }
    out
}

#[test]
fn every_preset_edit_and_loosen_decision_matches_the_golden_transcript() {
    let actual = transcript();
    if std::env::var_os("QUANTICK_BLESS").is_some() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/trading_lock/fixtures/rule_fields.golden.txt"
        );
        std::fs::write(path, &actual).expect("golden written");
        return;
    }
    for (line, (want, got)) in GOLDEN.lines().zip(actual.lines()).enumerate() {
        assert_eq!(got, want, "golden line {}", line + 1);
    }
    assert_eq!(actual.lines().count(), GOLDEN.lines().count(), "line count");
}
