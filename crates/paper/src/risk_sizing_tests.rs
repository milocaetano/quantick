use super::*;
use quantick_trading::{ExitPart, MoneySource};

fn d(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("test decimal literal")
}

fn brl() -> Currency {
    Currency::new("BRL").expect("BRL")
}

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

fn book() -> InstrumentBook {
    [("WIN$N".to_owned(), win())].into_iter().collect()
}

fn fixed(amount: &str) -> RiskSettings {
    RiskSettings {
        basis: RiskBasis::Amount,
        amount: d(amount),
        ..RiskSettings::default()
    }
}

fn long_stop(stop: &str) -> Bracket {
    Bracket::whole(Some(d(stop)), None)
}

/// The four values that always travel together, for a WIN$N ticket.
fn ctx<'a>(
    settings: &'a RiskSettings,
    capital: &'a Capital,
    book: &'a InstrumentBook,
    symbol: &'a str,
) -> RiskContext<'a> {
    RiskContext {
        settings,
        capital,
        book: PnlBook::declared_only(book),
        symbol,
    }
}

#[test]
fn the_lock_is_on_until_the_trader_turns_it_off() {
    assert!(
        RiskSettings::default().lock,
        "a risk per trade that can be exceeded by default is not a risk per trade"
    );
}

#[test]
fn fixed_risk_off_leaves_the_quantity_to_the_trader() {
    let state = evaluate(
        &ctx(&RiskSettings::default(), &Capital::new(), &book(), "WIN$N"),
        Side::Buy,
        d("140000"),
        &long_stop("139500"),
    );
    assert_eq!(state, RiskState::Off);
    assert_eq!(state.derived_quantity(), None);
    assert!(!state.blocks_entry(true));
    assert!(state.sentence().is_empty());
}

#[test]
fn a_symbol_with_no_declared_money_says_so_instead_of_sizing() {
    let state = evaluate(
        &ctx(&fixed("100"), &Capital::new(), &book(), "WDO$N"),
        Side::Buy,
        d("5432.5"),
        &long_stop("5425"),
    );
    assert_eq!(state.code(), "instrument_unknown");
    assert_eq!(state.derived_quantity(), None, "it never guesses a size");
    assert!(state.sentence().contains("WDO$N"));
    assert!(state.sentence().contains("point value"));
    assert!(
        !state.blocks_entry(true),
        "an unknown instrument is not an over-budget one: the lock lets it through"
    );
}

#[test]
fn a_sized_entry_carries_the_quantity_and_lets_it_through() {
    let state = evaluate(
        &ctx(&fixed("100"), &Capital::new(), &book(), "WIN$N"),
        Side::Buy,
        d("140000"),
        &long_stop("139800"),
    );
    assert_eq!(state.derived_quantity(), Some(d("2")));
    assert_eq!(state.code(), "short_of_budget");
    assert!(
        !state.blocks_entry(true),
        "inside the budget, nothing blocks"
    );
    assert!(state.sentence().contains("80 BRL"));
}

/// The trader's own scenario, at the policy layer this time: the kernel
/// reported the over-budget floor, and the lock is what refuses it.
#[test]
fn a_stop_too_wide_for_the_budget_is_blocked_while_the_lock_is_on() {
    let state = evaluate(
        &ctx(&fixed("100"), &Capital::new(), &book(), "WIN$N"),
        Side::Buy,
        d("140000"),
        &long_stop("136000"),
    );
    assert_eq!(state.code(), "clamped_at_minimum");
    assert_eq!(state.derived_quantity(), Some(Decimal::ONE));
    assert!(state.blocks_entry(true), "the lock refuses it");
    assert!(
        !state.blocks_entry(false),
        "turning the lock off is how a trader takes it anyway"
    );
}

/// The discreet line has to carry the three things a trader needs to act
/// on: what it costs, what they set, and the stop that would fit.
#[test]
fn the_over_budget_line_names_the_risk_the_budget_and_the_stop_that_would_fit() {
    let state = evaluate(
        &ctx(&fixed("100"), &Capital::new(), &book(), "WIN$N"),
        Side::Buy,
        d("140000"),
        &long_stop("136000"),
    );
    let sentence = state.sentence();
    assert!(sentence.contains("800 BRL"), "the real risk: {sentence}");
    assert!(sentence.contains("100 BRL"), "the budget: {sentence}");
    // 100 / (1 contract x 0.20) = 500 points.
    assert!(
        sentence.contains("500 pts"),
        "the stop that fits: {sentence}"
    );
    assert!(
        sentence.contains("raise the risk"),
        "what to do: {sentence}"
    );
}

#[test]
fn a_percentage_sizes_against_the_capital_declared_in_that_currency() {
    let settings = RiskSettings {
        basis: RiskBasis::PercentOfCapital,
        percent: d("2"),
        ..RiskSettings::default()
    };
    let capital: Capital = [("BRL".to_owned(), d("10000"))].into_iter().collect();
    let budget = budget_for(&settings, &capital, &brl()).expect("budget");
    assert_eq!(budget.amount, d("200"));
    assert_eq!(budget.currency, brl());
}

#[test]
fn a_percentage_in_a_currency_with_no_capital_is_refused_not_converted() {
    let settings = RiskSettings {
        basis: RiskBasis::PercentOfCapital,
        percent: d("2"),
        ..RiskSettings::default()
    };
    // Capital exists, but in another currency. Nothing here converts.
    let capital: Capital = [("BRL".to_owned(), d("10000"))].into_iter().collect();
    let usdt = Currency::new("USDT").expect("USDT");
    let refusal = budget_for(&settings, &capital, &usdt).expect_err("refuses");
    assert_eq!(refusal, BudgetRefusal::NoCapital(usdt));
    assert!(refusal.sentence().contains("converts"));
}

#[test]
fn an_entry_with_no_stop_is_reported_by_the_kernels_own_name() {
    let state = evaluate(
        &ctx(&fixed("100"), &Capital::new(), &book(), "WIN$N"),
        Side::Buy,
        d("140000"),
        &Bracket::none(),
    );
    assert_eq!(state, RiskState::Refused(SizeRefusal::NoStop));
    assert_eq!(state.code(), "refused");
    assert!(state.sentence().contains("needs a stop"));
    assert!(
        !state.blocks_entry(true),
        "an unsizable entry is not an over-budget one - the trader still types a size"
    );
}

/// A saved strategy's rungs carry absolute quantities, resolved at some
/// size; the last rung takes the rounding remainder. So the ladder that
/// rests at the sized quantity is not always the one whose weighted
/// distance produced that size, and the risk on screen has to be the one
/// the trader will really carry.
#[test]
fn a_ladder_whose_rungs_round_reports_the_risk_it_actually_carries() {
    let money = win();
    let budget = Money::new(d("100"), brl());
    // Sized on a weighted 300-point distance: 60.00 per contract.
    let weighted = RiskState::Sized {
        quantity: Decimal::ONE,
        risk: Money::new(d("60"), brl()),
        outcome: SizeOutcome::RoundedDown,
        budget: budget.clone(),
    };
    // The ladder that actually rests puts the whole contract on the far
    // rung - one contract cannot be split in halves - so the real risk
    // is the 400-point stop, not the weighted mean.
    let resting = Bracket::whole(Some(d("139600")), None);
    let restated =
        quantick_trading::risk_at(Side::Buy, d("140000"), &resting, Decimal::ONE, &money)
            .expect("risk");
    assert_eq!(restated.amount, d("80"), "400 points x 0.20 x 1");
    let state = with_restated_risk(weighted, restated);
    match state {
        RiskState::Sized { risk, quantity, .. } => {
            assert_eq!(risk.amount, d("80"), "not the 60 the weighting predicted");
            assert_eq!(quantity, Decimal::ONE, "the size is not chased");
        }
        other => panic!("still inside the budget, so still sized: {other:?}"),
    }
}

/// The same restatement, when the rounding pushes the real risk *past*
/// the budget: the state has to change, because the lock acts on it.
#[test]
fn a_restated_risk_over_the_budget_becomes_an_over_budget_state() {
    let budget = Money::new(d("100"), brl());
    let sized = RiskState::Sized {
        quantity: Decimal::ONE,
        risk: Money::new(d("60"), brl()),
        outcome: SizeOutcome::RoundedDown,
        budget,
    };
    let state = with_restated_risk(sized, Money::new(d("120"), brl()));
    assert_eq!(state.code(), "clamped_at_minimum");
    assert!(
        state.blocks_entry(true),
        "a ladder that rounded past the budget is refused like any other"
    );
}

#[test]
fn the_hook_stands_a_fixed_risk_up_with_no_instrument_declared() {
    let hook = parse_hook("100").expect("parses");
    assert_eq!(hook.settings.basis, RiskBasis::Amount);
    assert_eq!(hook.settings.amount, d("100"));
    assert!(hook.settings.lock, "the lock stands unless asked otherwise");
    assert_eq!(
        hook.money, None,
        "an undeclared instrument is a state worth photographing"
    );
}

#[test]
fn the_hook_can_declare_the_instruments_money_too() {
    let hook = parse_hook("100:0.20:1:BRL").expect("parses");
    let money = hook.money.expect("money");
    assert_eq!(money.point_value, d("0.20"));
    assert_eq!(money.size_step, Decimal::ONE);
    assert_eq!(money.currency, brl());
}

#[test]
fn the_hook_takes_the_lock_down_on_request() {
    let hook = parse_hook("100:0.20:1:BRL:unlocked").expect("parses");
    assert!(
        !hook.settings.lock,
        "the only way a capture reaches an over-budget entry that still places"
    );
}

#[test]
fn the_hook_declares_a_capital_for_the_percentage_it_asks_for() {
    let hook = parse_hook("2%@10000:0.20:1:BRL").expect("parses");
    assert_eq!(hook.settings.basis, RiskBasis::PercentOfCapital);
    assert_eq!(hook.settings.percent, d("2"));
    assert_eq!(hook.capital.get("BRL"), Some(&d("10000")));
    let budget = budget_for(&hook.settings, &hook.capital, &brl()).expect("budget");
    assert_eq!(budget.amount, d("200"));
}

#[test]
fn a_hook_that_does_not_parse_is_refused_rather_than_defaulted() {
    for spec in [
        "",
        "nonsense",
        "0",
        "-5",
        // The money triple is all-or-nothing: a point value with no
        // currency would put a figure on screen in a currency nobody
        // chose.
        "100:0.20",
        "100:0.20:1",
        "100:0.20:1:BRL:extra",
        // A percentage with no currency has no capital to key.
        "2%@10000",
        "2%@0:0.20:1:BRL",
    ] {
        assert_eq!(parse_hook(spec), None, "spec {spec:?}");
    }
}

/// A ladder's geometry is read at a fixed scale, so a rung whose share
/// would round away at the trader's own quantity still counts. Before
/// this, probing at one collapsed a 50/50 ladder to its last rung, and
/// the size that produced went into the field that was the next frame's
/// probe - the number depended on how long the ticket had been open.
#[test]
fn a_two_rung_ladder_is_read_at_a_scale_where_no_rung_rounds_away() {
    let settings = fixed("100");
    let capital = Capital::new();
    let book = book();
    let context = ctx(&settings, &capital, &book, "WIN$N");
    let resolve = |quantity: Decimal| {
        // A 50/50 ladder, resolved the way `OrderStrategy` resolves one:
        // each rung takes its share of the quantity, rounded, and a rung
        // that rounds to nothing is dropped.
        let half = (quantity / Decimal::TWO).round();
        if half <= Decimal::ZERO {
            return Bracket::whole(Some(d("139600")), None);
        }
        Bracket::ladder(&[
            ExitPart {
                quantity: Some(half),
                stop_loss: Some(d("139800")),
                take_profit: None,
            },
            ExitPart {
                quantity: Some(quantity - half),
                stop_loss: Some(d("139600")),
                take_profit: None,
            },
        ])
        .expect("ladder")
    };
    let (state, _) = sized_for_aim(&context, Side::Buy, d("140000"), &resolve);
    // Weighted distance is (200 + 400) / 2 = 300 points, so 60.00 a
    // contract and 100 / 60 = 1. Read at the collapsed single rung it
    // would have been 400 points, 80.00, and still 1 - but on a wider
    // budget the two answers diverge, which the next assertion pins.
    assert_eq!(state.derived_quantity(), Some(Decimal::ONE));

    let settings = fixed("600");
    let context = ctx(&settings, &capital, &book, "WIN$N");
    let (state, _) = sized_for_aim(&context, Side::Buy, d("140000"), &resolve);
    // 600 / 60 = 10 on the true weighted distance; the collapsed rung
    // would have said 600 / 80 = 7.
    assert_eq!(
        state.derived_quantity(),
        Some(Decimal::TEN),
        "the ladder was read at its own geometry, not at a probe of one"
    );
}

/// The same aim, asked twice, answers the same. The old probe read the
/// quantity field, which the answer then rewrote.
#[test]
fn sizing_an_aim_twice_gives_the_same_answer() {
    let settings = fixed("100");
    let capital = Capital::new();
    let book = book();
    let context = ctx(&settings, &capital, &book, "WIN$N");
    let resolve = |_: Decimal| Bracket::whole(Some(d("139800")), None);
    let first = sized_for_aim(&context, Side::Buy, d("140000"), &resolve).0;
    let second = sized_for_aim(&context, Side::Buy, d("140000"), &resolve).0;
    assert_eq!(first.derived_quantity(), second.derived_quantity());
}

/// An amount entered in one currency is refused on an instrument that
/// trades in another, never re-stamped. Re-stamping turned a hundred
/// reais into a hundred dollars on a tab switch.
#[test]
fn an_amount_entered_in_another_currency_is_refused_not_restamped() {
    let settings = RiskSettings {
        basis: RiskBasis::Amount,
        amount: d("100"),
        amount_currency: Some(brl()),
        ..RiskSettings::default()
    };
    let usdt = Currency::new("USDT").expect("USDT");
    let refusal = budget_for(&settings, &Capital::new(), &usdt).expect_err("refuses");
    assert_eq!(
        refusal,
        BudgetRefusal::AmountInAnotherCurrency {
            budget: Money::new(d("100"), brl()),
            instrument: usdt,
        }
    );
    assert!(refusal.sentence().contains("converts"));
}

/// An over-budget state above the floor must not call itself the floor:
/// at five contracts, "the smallest size is 5" names the one move the
/// trader cannot make.
#[test]
fn an_over_budget_state_above_the_floor_says_the_size_can_come_down() {
    let budget = Money::new(d("100"), brl());
    let sized = RiskState::Sized {
        quantity: d("5"),
        risk: Money::new(d("60"), brl()),
        outcome: SizeOutcome::RoundedDown,
        budget,
    };
    let state = with_restated_risk(sized, Money::new(d("120"), brl()));
    let sentence = state.sentence();
    assert!(
        !sentence.contains("smallest size"),
        "five is not the smallest size: {sentence}"
    );
    assert!(sentence.contains("Reduce the size"), "{sentence}");
}

/// The sidecar is data, not a label: a crypto size step and a max size
/// finer than the two display decimals survive a save-and-load.
#[test]
fn instrument_money_saves_exact_digits() {
    let fine = InstrumentMoney {
        point_value: d("0.125"),
        size_step: d("0.001"),
        min_size: d("0.123"),
        max_size: Some(d("0.125")),
        ..win()
    };
    let book: InstrumentBook = [("BTCUSDT".to_owned(), fine)].into_iter().collect();
    let records = records_from_book(&book);
    let record = &records["BTCUSDT"];
    assert_eq!(record.point_value, "0.125");
    assert_eq!(record.size_step, "0.001");
    assert_eq!(record.min_size.as_deref(), Some("0.123"));
    assert_eq!(record.max_size.as_deref(), Some("0.125"));
    assert_eq!(records_from_book(&book_from_records(&records)), records);
}

#[test]
fn the_basis_token_round_trips() {
    for basis in [
        RiskBasis::Off,
        RiskBasis::Amount,
        RiskBasis::PercentOfCapital,
    ] {
        assert_eq!(RiskBasis::from_token(basis.token()), Some(basis));
    }
    assert_eq!(RiskBasis::from_token("nonsense"), None);
}
