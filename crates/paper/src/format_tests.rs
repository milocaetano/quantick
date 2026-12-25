use super::*;

#[test]
fn only_a_signed_number_is_a_signed_figure() {
    assert_eq!(signed_figure("+24.77 "), Some(Decimal::new(2477, 2)));
    assert_eq!(signed_figure("-3"), Some(Decimal::from(-3)));
    for word in ["24.77", "+", "-pts", "x", ""] {
        assert_eq!(signed_figure(word), None, "{word:?}");
    }
    assert!(has_signed_figure("TP 2 +45.00 BRL"));
    assert!(!has_signed_figure("BUY LMT 2 @ 75916.41"));
}

#[test]
fn signed_points_always_carry_their_sign() {
    assert_eq!(fmt_signed_points(Decimal::from(12)), "+12");
    assert_eq!(fmt_signed_points(Decimal::from(-3)), "-3");
    assert_eq!(fmt_signed_points(Decimal::ZERO), "0");
}

#[test]
fn compact_points_fit_a_day_cell() {
    for (value, spelled) in [
        (Decimal::new(125_050, 2), "+1250"),
        (Decimal::new(-125_099, 2), "-1250"),
        (Decimal::from(9_999), "+9999"),
        (Decimal::from(10_000), "+10k"),
        (Decimal::from(-12_480), "-12k"),
        (Decimal::from(999_999), "+999k"),
        (Decimal::from(-1_250_000), "-1M"),
        (Decimal::new(75, 2), "0"),
        (Decimal::new(-75, 2), "0"),
        (Decimal::ZERO, "0"),
    ] {
        let text = fmt_compact_signed_points(value);
        assert_eq!(text, spelled, "{value}");
        assert!(text.len() <= 5, "{text}");
    }
}

#[test]
fn display_values_carry_at_most_two_decimals() {
    let third = Decimal::from(4) / Decimal::from(3);
    assert_eq!(fmt_decimal(third), "1.33");
    assert_eq!(fmt_decimal(Decimal::new(-5, 3)), "-0.005");
    assert_eq!(fmt_decimal(Decimal::new(510, 2)), "5.1");
    assert_eq!(fmt_decimal(Decimal::from(12)), "12");
    assert_eq!(fmt_decimal(Decimal::ZERO), "0");
    assert_eq!(fmt_signed_points(third), "+1.33");
}

#[test]
fn an_exit_reason_reads_as_words() {
    use quantick_trading::ExitReason;
    for (reason, word) in [
        (ExitReason::StopLoss, "stop loss"),
        (ExitReason::TakeProfit, "take profit"),
        (ExitReason::Manual, "manual"),
        (ExitReason::Reversal, "reversal"),
        (ExitReason::Reset, "reset"),
        (ExitReason::KillSwitch, "kill switch"),
    ] {
        assert_eq!(exit_reason_word(reason), word, "{reason:?}");
    }
}

#[test]
fn drift_reads_the_entry_row_against_the_pane_edges() {
    assert_eq!(entry_drift(50.0, 0.0, 400.0), EntryDrift::OnScreen);
    assert_eq!(entry_drift(-1.0, 0.0, 400.0), EntryDrift::Above);
    assert_eq!(entry_drift(401.0, 0.0, 400.0), EntryDrift::Below);
}

#[test]
fn the_caret_names_the_price_and_the_direction() {
    let summary = PositionSummary {
        side: Side::Buy,
        quantity: Decimal::ONE,
        avg_price: Decimal::new(1055, 1),
        open_points: None,
        stop_loss: None,
        take_profit: None,
        laddered: false,
        last_read: false,
    };
    assert_eq!(
        caret_text(&summary, EntryDrift::OnScreen, Prices::default()),
        None
    );
    let above =
        caret_text(&summary, EntryDrift::Above, Prices::default()).expect("off-screen carets");
    assert!(
        above.contains("105.5") && above.contains("above"),
        "{above}"
    );
    let below =
        caret_text(&summary, EntryDrift::Below, Prices::default()).expect("off-screen carets");
    assert!(below.contains("below"), "{below}");
}

#[test]
fn exact_values_never_round() {
    assert_eq!(fmt_exact(Decimal::new(13_333, 4)), "1.3333");
    assert_eq!(fmt_exact(Decimal::new(510, 2)), "5.1");
}

/// An order's price keeps every digit whatever the market's decimals, and is
/// filled to them; a computed price rounds to them, never under two places.
#[test]
fn an_order_price_is_written_in_full_and_an_average_on_the_market_decimals() {
    for (name, price, decimals, order, average) in [
        (
            "eight decimals",
            Decimal::new(180_026, 8),
            8,
            "0.00180026",
            "0.00180026",
        ),
        (
            "its neighbour",
            Decimal::new(179_918, 8),
            8,
            "0.00179918",
            "0.00179918",
        ),
        (
            "a round one",
            Decimal::new(18, 4),
            8,
            "0.00180000",
            "0.00180000",
        ),
        (
            "four decimals",
            Decimal::new(12_345, 4),
            4,
            "1.2345",
            "1.2345",
        ),
        (
            "before the market is known",
            Decimal::new(12_345, 4),
            0,
            "1.2345",
            "1.23",
        ),
        (
            "a tiny one before the market is known",
            Decimal::new(180_026, 8),
            0,
            "0.00180026",
            "0.0018",
        ),
        (
            "whole points",
            Decimal::new(16_761_000, 2),
            0,
            "167610",
            "167610",
        ),
        (
            "between two ticks",
            Decimal::new(1_676_125, 1),
            0,
            "167612.5",
            "167612.5",
        ),
    ] {
        let prices = Prices { decimals };
        assert_eq!(prices.order(price), order, "{name}");
        assert_eq!(prices.average(price), average, "{name}");
    }
    // A break-even stop rests on the average itself, repeating or not.
    let break_even = Decimal::new(30_002, 2) / Decimal::from(3);
    assert_eq!(Prices { decimals: 2 }.order(break_even), "100.01");
    assert_eq!(Prices { decimals: 8 }.order(break_even), "100.00666667");
    // The axis writes every price in the market's decimals, no more, no fewer.
    for (decimals, price, text) in [
        (0, Decimal::new(17_980_643, 2), "179806"),
        (0, Decimal::new(179_805, 0), "179805"),
        (2, break_even, "100.01"),
        (4, Decimal::new(101, 3), "0.1010"),
        (8, Decimal::new(180_026, 8), "0.00180026"),
    ] {
        assert_eq!(Prices { decimals }.axis(price), text);
    }
    let third = Decimal::ONE / Decimal::from(3);
    assert_eq!(Prices { decimals: 8 }.average(third), "0.33333333");
    assert_eq!(Prices::default().average(third), "0.33");
}
