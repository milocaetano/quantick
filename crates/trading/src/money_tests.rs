use super::*;
use crate::order::ExitPart;

fn d(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("test decimal literal")
}

fn brl() -> Currency {
    Currency::new("BRL").expect("BRL")
}

/// B3's mini index, at the point value the trader reported. A fixture,
/// not a claim about B3: the app never compiles an instrument's money in.
fn win() -> InstrumentMoney {
    InstrumentMoney {
        point_value: d("0.20"),
        size_step: Decimal::ONE,
        min_size: Decimal::ONE,
        max_size: None,
        currency: brl(),
        source: MoneySource::Declared,
    }
}

/// A linear crypto pair: quantity in the base asset, one point of price
/// worth one unit of the quote asset per unit held.
fn btc() -> InstrumentMoney {
    InstrumentMoney {
        point_value: Decimal::ONE,
        size_step: d("0.00001"),
        min_size: d("0.00001"),
        max_size: None,
        currency: Currency::new("USDT").expect("USDT"),
        source: MoneySource::Declared,
    }
}

fn budget(amount: &str) -> Money {
    Money::new(d(amount), brl())
}

fn long_stop(stop: &str) -> Bracket {
    Bracket::whole(Some(d(stop)), None)
}

#[test]
fn an_exact_budget_buys_a_whole_number_of_contracts() {
    let sized = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("139500"),
        &budget("100"),
        &win(),
    )
    .expect("sizes");
    assert_eq!(sized.quantity, Decimal::ONE);
    assert_eq!(sized.risk.amount, d("100"));
    assert_eq!(sized.risk.currency, brl());
    assert_eq!(sized.outcome, SizeOutcome::Exact);
}

#[test]
fn a_budget_that_does_not_divide_rounds_the_quantity_down() {
    // 200 points x 0.20 = 40.00 per contract; 100 / 40 = 2.5.
    let sized = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("139800"),
        &budget("100"),
        &win(),
    )
    .expect("sizes");
    assert_eq!(sized.quantity, d("2"), "2.5 contracts must never become 3");
    assert_eq!(sized.risk.amount, d("80"));
    assert_eq!(sized.outcome, SizeOutcome::RoundedDown);
}

/// The trader's own scenario: a stop so wide that one contract - the
/// smallest position that exists - already loses more than the budget.
/// The kernel reports it; whether such an entry may be placed is the
/// surface's lock to decide.
#[test]
fn the_traders_clamp_a_wide_stop_floors_at_one_contract_over_budget() {
    // 4000 points x 0.20 = 800.00 for a single contract.
    let sized = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("136000"),
        &budget("100"),
        &win(),
    )
    .expect("reports rather than refuses");
    assert_eq!(sized.quantity, Decimal::ONE);
    assert_eq!(sized.risk.amount, d("800"));
    assert_eq!(sized.outcome, SizeOutcome::FlooredAboveBudget);
}

#[test]
fn a_tight_stop_is_capped_by_the_instrument_not_by_the_budget() {
    let mut win = win();
    win.max_size = Some(d("50"));
    // 5 points x 0.20 = 1.00 per contract; the budget would buy 100.
    let sized = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("139995"),
        &budget("100"),
        &win,
    )
    .expect("sizes");
    assert_eq!(sized.quantity, d("50"));
    assert_eq!(sized.risk.amount, d("50"));
    assert_eq!(sized.outcome, SizeOutcome::CappedAtMax);
}

#[test]
fn a_fractional_size_step_lands_on_the_grid_and_under_the_budget() {
    let money = btc();
    let budget = Money::new(d("100"), money.currency.clone());
    let sized = size_for_risk(
        Side::Buy,
        d("68000"),
        &Bracket::whole(Some(d("67150")), None),
        &budget,
        &money,
    )
    .expect("sizes");
    assert_eq!(sized.quantity, d("0.11764"));
    assert!(
        sized.risk.amount <= d("100"),
        "risk {} must not exceed the budget",
        sized.risk.amount
    );
    assert_eq!(sized.outcome, SizeOutcome::RoundedDown);
}

#[test]
fn a_short_entry_is_sized_off_a_stop_above_it() {
    let sized = size_for_risk(
        Side::Sell,
        d("140000"),
        &Bracket::whole(Some(d("140500")), None),
        &budget("100"),
        &win(),
    )
    .expect("sizes");
    assert_eq!(sized.quantity, Decimal::ONE);
    assert_eq!(sized.risk.amount, d("100"));
}

#[test]
fn a_stop_at_the_entry_is_refused_by_name() {
    let refusal = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("140000"),
        &budget("100"),
        &win(),
    )
    .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::StopAtEntry);
}

#[test]
fn a_stop_on_the_winning_side_is_refused_by_name() {
    let refusal = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("140500"),
        &budget("100"),
        &win(),
    )
    .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::StopOnWrongSide);
}

#[test]
fn an_entry_with_no_stop_cannot_be_sized() {
    let refusal = size_for_risk(
        Side::Buy,
        d("140000"),
        &Bracket::none(),
        &budget("100"),
        &win(),
    )
    .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::NoStop);
}

#[test]
fn an_entry_protected_only_by_a_target_cannot_be_sized() {
    let refusal = size_for_risk(
        Side::Buy,
        d("140000"),
        &Bracket::whole(None, Some(d("141000"))),
        &budget("100"),
        &win(),
    )
    .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::NoStop);
}

#[test]
fn a_budget_of_zero_or_less_is_refused() {
    for amount in ["0", "-5"] {
        let refusal = size_for_risk(
            Side::Buy,
            d("140000"),
            &long_stop("139500"),
            &Money::new(d(amount), brl()),
            &win(),
        )
        .expect_err("refuses");
        assert_eq!(refusal, SizeRefusal::BudgetNotPositive, "budget {amount}");
    }
}

#[test]
fn a_budget_in_another_currency_is_refused_rather_than_converted() {
    let refusal = size_for_risk(
        Side::Buy,
        d("140000"),
        &long_stop("139500"),
        &Money::new(d("100"), Currency::new("USD").expect("USD")),
        &win(),
    )
    .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::CurrencyMismatch);
}

#[test]
fn an_unusable_size_grid_is_refused_by_name() {
    for (step, min) in [("0", "1"), ("1", "0"), ("-1", "1")] {
        let mut money = win();
        money.size_step = d(step);
        money.min_size = d(min);
        let refusal = size_for_risk(
            Side::Buy,
            d("140000"),
            &long_stop("139500"),
            &budget("100"),
            &money,
        )
        .expect_err("refuses");
        assert_eq!(
            refusal,
            SizeRefusal::UnusableSizeGrid,
            "step {step} min {min}"
        );
    }
}

/// A saved strategy's ladder: the entry is protected in rungs, each with
/// its own stop, so the risk per unit is the share-weighted distance.
#[test]
fn a_ladder_is_sized_on_its_share_weighted_stop_distance() {
    let bracket = Bracket::ladder(&[
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(d("139800")),
            take_profit: Some(d("140400")),
        },
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(d("139600")),
            take_profit: Some(d("140800")),
        },
    ])
    .expect("ladder");
    // Weighted distance (200 + 400) / 2 = 300 points; 300 x 0.20 = 60.00.
    let per_unit = stop_distance_per_unit(Side::Buy, d("140000"), &bracket).expect("distance");
    assert_eq!(per_unit, d("300"));

    let sized =
        size_for_risk(Side::Buy, d("140000"), &bracket, &budget("100"), &win()).expect("sizes");
    assert_eq!(sized.quantity, Decimal::ONE);
    assert_eq!(sized.risk.amount, d("60"));
    assert_eq!(sized.outcome, SizeOutcome::RoundedDown);
}

/// The weights are shares, so the same ladder resolved at a different
/// quantity must give the same per-unit distance. Without this, sizing a
/// ladder would depend on the quantity it was resolved at - which is the
/// quantity sizing is trying to compute.
#[test]
fn a_ladders_per_unit_distance_does_not_depend_on_the_quantity_it_was_resolved_at() {
    let at_two = Bracket::ladder(&[
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(d("139800")),
            take_profit: None,
        },
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(d("139600")),
            take_profit: None,
        },
    ])
    .expect("ladder");
    let at_six = Bracket::ladder(&[
        ExitPart {
            quantity: Some(d("3")),
            stop_loss: Some(d("139800")),
            take_profit: None,
        },
        ExitPart {
            quantity: Some(d("3")),
            stop_loss: Some(d("139600")),
            take_profit: None,
        },
    ])
    .expect("ladder");
    assert_eq!(
        stop_distance_per_unit(Side::Buy, d("140000"), &at_two),
        stop_distance_per_unit(Side::Buy, d("140000"), &at_six),
    );
}

#[test]
fn a_ladder_rung_without_a_stop_is_refused_by_name() {
    let bracket = Bracket::ladder(&[
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(d("139800")),
            take_profit: None,
        },
        ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: None,
            take_profit: Some(d("140800")),
        },
    ])
    .expect("ladder");
    let refusal = size_for_risk(Side::Buy, d("140000"), &bracket, &budget("100"), &win())
        .expect_err("refuses");
    assert_eq!(refusal, SizeRefusal::PartWithoutStop);
}

#[test]
fn the_readout_and_the_sizer_agree_on_the_same_stop() {
    let bracket = long_stop("139800");
    let sized =
        size_for_risk(Side::Buy, d("140000"), &bracket, &budget("100"), &win()).expect("sizes");
    let readout = risk_at(Side::Buy, d("140000"), &bracket, sized.quantity, &win()).expect("reads");
    assert_eq!(readout, sized.risk);
}

/// The postcondition the whole feature rests on, swept rather than
/// spot-checked: the risk returned never exceeds the budget unless the
/// minimum tradable size made that impossible. This is what proves the
/// rounding is a floor and that `Decimal`'s 28-digit division never
/// nudged a quantity one step up.
#[test]
fn the_returned_risk_never_exceeds_the_budget_except_at_the_floor() {
    let money = win();
    for stop_points in 1..400_i64 {
        for budget_amount in [7_i64, 40, 100, 333, 1000] {
            let entry = d("140000");
            let bracket = Bracket::whole(Some(entry - Decimal::from(stop_points)), None);
            let budget = Money::new(Decimal::from(budget_amount), brl());
            let sized = size_for_risk(Side::Buy, entry, &bracket, &budget, &money).expect("sizes");
            assert!(
                sized.quantity >= money.min_size,
                "quantity {} below the minimum",
                sized.quantity
            );
            if sized.outcome == SizeOutcome::FlooredAboveBudget {
                assert_eq!(sized.quantity, money.min_size);
                assert!(sized.risk.amount > budget.amount);
            } else {
                assert!(
                    sized.risk.amount <= budget.amount,
                    "risk {} over budget {} at {stop_points} points",
                    sized.risk.amount,
                    budget.amount
                );
            }
        }
    }
}
