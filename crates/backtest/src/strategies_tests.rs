use super::*;
use quantick_trading::{Order, Position};

fn account<'a>(position: Option<&'a Position>, orders: &'a [Order]) -> Account<'a> {
    Account {
        position,
        orders,
        mark_price: Some(Decimal::from(100)),
        mark_timestamp_ms: Some(0),
        closed_trades: 0,
        realized_points: Decimal::ZERO,
    }
}

fn long(quantity: u64) -> Position {
    Position {
        side: Side::Buy,
        quantity: Decimal::from(quantity),
        avg_price: Decimal::from(100),
        opened_ms: 0,
        opened_agg_id: 1,
        low_price: Decimal::from(100),
        high_price: Decimal::from(100),
        stop_loss: None,
        take_profit: None,
        origin: None,
    }
}

#[test]
fn holding_the_wanted_side_issues_nothing() {
    let held = long(1);
    let commands = follow(
        Some(Side::Buy),
        Decimal::ONE,
        Protection::default(),
        &account(Some(&held), &[]),
    );
    assert!(commands.is_empty(), "already long: {commands:?}");
}

#[test]
fn a_flip_closes_before_it_enters() {
    let held = long(1);
    let commands = follow(
        Some(Side::Sell),
        Decimal::ONE,
        Protection::default(),
        &account(Some(&held), &[]),
    );
    assert_eq!(commands.len(), 2, "{commands:?}");
    assert_eq!(commands[0], Command::ClosePosition);
    assert!(matches!(
        commands[1],
        Command::PlaceMarket {
            side: Side::Sell,
            ..
        }
    ));
}

#[test]
fn going_flat_closes_and_a_flat_account_wanting_nothing_stays_quiet() {
    let held = long(1);
    assert_eq!(
        follow(
            None,
            Decimal::ONE,
            Protection::default(),
            &account(Some(&held), &[])
        ),
        vec![Command::ClosePosition]
    );
    assert!(
        follow(
            None,
            Decimal::ONE,
            Protection::default(),
            &account(None, &[])
        )
        .is_empty()
    );
}

#[test]
fn protection_is_measured_from_the_mark_and_needs_one() {
    let protection = Protection {
        stop_points: Some(Decimal::from(10)),
        target_points: Some(Decimal::from(20)),
    };
    let long_bracket = protection.bracket(Side::Buy, Some(Decimal::from(100)));
    assert_eq!(long_bracket.stop_loss(), Some(Decimal::from(90)));
    assert_eq!(long_bracket.take_profit(), Some(Decimal::from(120)));

    let short_bracket = protection.bracket(Side::Sell, Some(Decimal::from(100)));
    assert_eq!(short_bracket.stop_loss(), Some(Decimal::from(110)));
    assert_eq!(short_bracket.take_profit(), Some(Decimal::from(80)));

    assert!(
        protection.bracket(Side::Buy, None).is_empty(),
        "no mark, no invented levels"
    );
    // A target below zero is not a price; it is dropped rather than sent.
    let absurd = Protection {
        stop_points: None,
        target_points: Some(Decimal::from(500)),
    };
    assert!(
        absurd
            .bracket(Side::Sell, Some(Decimal::from(100)))
            .is_empty()
    );
}

#[test]
#[should_panic(expected = "fast EMA must be shorter")]
fn an_ema_cross_of_equal_lengths_is_refused_at_construction() {
    let _ = EmaCross::new(9, 9, Decimal::ONE, Protection::default(), false);
}

#[test]
fn a_script_that_does_not_compile_reports_the_compiler_error() {
    let outcome = PlotSignal::compile(
        "broken",
        "indicator(\"x\")\nplot(",
        0,
        Decimal::ONE,
        Protection::default(),
    );
    // `PlotSignal` holds a compiled script and is deliberately not
    // `Debug`, so the error side is matched rather than unwrapped.
    let Err(errors) = outcome else {
        panic!("an unclosed call is not valid Pine");
    };
    assert!(!errors.is_empty());
    let rendered = errors[0].render("broken.pine", "indicator(\"x\")\nplot(");
    assert!(rendered.contains("broken.pine:2"), "{rendered}");
}
