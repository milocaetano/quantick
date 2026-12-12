use super::RULE_FIELDS;
use crate::trading_lock::{LockMode, LockRules, Preset};
use rust_decimal::Decimal;

#[test]
fn two_broken_numbers_name_the_one_the_trader_was_always_told_first() {
    type Edit = fn(&mut LockRules);
    let cases: [(Edit, Edit, &str); 4] = [
        (
            |r| r.daily_loss.final_contract_points = 300.into(),
            |r| r.stop.max_points_per_contract = Decimal::ZERO,
            "stop distance",
        ),
        (
            |r| r.daily_loss.final_contract_points = 300.into(),
            |r| r.auto_flatten.overshoot_points = Decimal::NEGATIVE_ONE,
            "last contract margin must be at most",
        ),
        (
            |r| r.daily_loss.final_contract_points = Decimal::ZERO,
            |r| r.stop.max_points_per_contract = Decimal::ZERO,
            "last contract margin must be above",
        ),
        (
            |r| r.auto_flatten.overshoot_points = Decimal::NEGATIVE_ONE,
            |r| r.pause.after_losses = 0,
            "auto-flatten overshoot",
        ),
    ];
    for (one, other, named) in cases {
        let mut rules = Preset::Standard.rules(LockMode::Refuse);
        one(&mut rules);
        other(&mut rules);
        let said = rules.validate().expect_err("refused").to_string();
        assert!(said.starts_with(&format!("the {named}")), "{named}: {said}");
    }
}

#[test]
fn every_max_names_a_row_of_the_table() {
    for field in &RULE_FIELDS {
        if let Some(max) = field.max {
            assert!(
                RULE_FIELDS.iter().any(|bound| bound.key == max),
                "{}: its max {max} is no row, so its bound would never be checked",
                field.key
            );
        }
    }
}
