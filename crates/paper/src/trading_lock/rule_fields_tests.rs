use super::{MOST_POINTS, RULE_FIELDS};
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

/// A number with one reading is read as typed, one with two is refused with
/// both; a typed number the form writes back reads as itself.
#[test]
fn a_number_that_reads_two_ways_is_refused_and_plain_ones_read_as_typed() {
    let unclear = |typed: &str, meant: &str| {
        Err(format!(
            "'{typed}' could mean {meant} - type it plainly, as {meant}"
        ))
    };
    let not_a_number = |typed: &str| Err(format!("is not a number: '{typed}'"));
    let cases = [
        ("1000", Ok("1000")),
        (" 0.5 ", Ok("0.5")),
        ("12.5", Ok("12.5")),
        ("0.125", Ok("0.125")),
        ("1.2500", Ok("1.25")),
        ("1234.500", Ok("1234.5")),
        ("1.000", unclear("1.000", "1000 or 1")),
        ("1,000", unclear("1,000", "1000 or 1")),
        ("12.500", unclear("12.500", "12500 or 12.5")),
        ("1.125", unclear("1.125", "1125 or 1.1250")),
        ("-1.000", unclear("-1.000", "-1000 or -1")),
        ("1.200,50", unclear("1.200,50", "1200.5")),
        ("1,200.50", unclear("1,200.50", "1200.5")),
        ("1.000.000", unclear("1.000.000", "1000000")),
        ("12,5", unclear("12,5", "12.5")),
        ("0,125", unclear("0,125", "0.125")),
        ("1.2.3", not_a_number("1.2.3")),
        ("12.00,5", not_a_number("12.00,5")),
        ("1,2x", not_a_number("1,2x")),
        (",", not_a_number(",")),
        ("", not_a_number("")),
    ];
    let limit = &RULE_FIELDS[1];
    for (typed, wanted) in cases {
        let mut rules = LockRules::default();
        let read = limit
            .read(&mut rules, typed)
            .map(|()| rules.daily_loss.limit_points)
            .map_err(|error| error.to_string());
        let wanted = wanted
            .map(|plain| plain.parse::<Decimal>().expect(plain))
            .map_err(|why| format!("the day loss limit {why}"));
        assert_eq!(read, wanted, "{typed}");
        if read.is_ok() {
            let mut again = LockRules::default();
            assert_eq!(limit.read(&mut again, &limit.text(&rules)), Ok(()));
            assert_eq!(again, rules, "{typed}: written back");
        }
    }
    let mut rules = LockRules::default();
    rules.daily_loss.limit_points = Decimal::new(1125, 3);
    let text = limit.text(&rules);
    assert_eq!(limit.read(&mut rules, &text), Ok(()), "{text}");
    assert_eq!(rules.daily_loss.limit_points, Decimal::new(1125, 3));
}

/// Every number of the form refuses "1.000", its rules untouched.
#[test]
fn no_number_of_the_rules_guesses_at_a_thousands_mark() {
    for field in &RULE_FIELDS {
        let mut rules = LockRules::default();
        let said = field.read(&mut rules, "1.000").expect_err(field.key);
        let words = match field.key {
            "cutoff.at" => "must be a time like 12:00",
            _ => "could mean 1000 or 1 ",
        };
        assert!(said.to_string().contains(words), "{}: {said}", field.key);
        assert_eq!(rules, LockRules::default(), "{}", field.key);
    }
}

/// The lock computes a day under the largest limit and overshoot it takes,
/// and under the smallest margin; one point more is refused.
#[test]
fn the_largest_numbers_taken_never_overflow_the_day() {
    use crate::route::Route;
    use crate::trading_lock::{ClockTime, LossBasis, MarkBasis, TradingLock};
    use quantick_engine::civil::CivilDate;

    for basis in [LossBasis::Net, LossBasis::Gross, LossBasis::Peak] {
        let mut rules = Preset::Standard.rules(LockMode::Refuse);
        rules.max_size.enabled = false;
        rules.daily_loss.basis = basis;
        rules.daily_loss.limit_points = MOST_POINTS;
        rules.auto_flatten.overshoot_points = MOST_POINTS;
        rules.daily_loss.contract_margin_points = Decimal::new(1, 28);
        rules.daily_loss.final_contract_points = Decimal::new(1, 28);
        assert_eq!(rules.validate(), Ok(()));

        let mut lock = TradingLock::new(rules.clone(), None);
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        assert_eq!(lock.check_flatten(Route::Sim), None);
        assert!(!lock.report().routes[0].locked, "{basis:?}");
        let least = Decimal::new(1, 8);
        let entry = MarkBasis::Flat {
            price: Decimal::ONE,
            quantity: least,
        };
        assert!(lock.marks(Route::Sim, &entry, least).is_some());

        let more = MOST_POINTS + Decimal::ONE;
        rules.daily_loss.limit_points = more;
        assert!(rules.validate().is_err(), "{basis:?}: the limit");
        rules.daily_loss.limit_points = MOST_POINTS;
        rules.auto_flatten.overshoot_points = more;
        assert!(rules.validate().is_err(), "{basis:?}: the overshoot");
    }
}
