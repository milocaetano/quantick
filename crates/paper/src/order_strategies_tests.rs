use super::*;

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

/// The strategy from the trader's own editor: half at eighty ticks with
/// forty of risk, half at twenty with twenty-five.
fn two_row() -> OrderStrategy {
    OrderStrategy {
        name: "Str ClaudeVEr".to_owned(),
        rows: vec![
            StrategyRow {
                share_percent: dec(50),
                gain_ticks: Some(80),
                loss_ticks: Some(40),
                gain_points: None,
                loss_points: None,
            },
            StrategyRow {
                share_percent: dec(50),
                gain_ticks: Some(20),
                loss_ticks: Some(25),
                gain_points: None,
                loss_points: None,
            },
        ],
    }
}

#[test]
fn a_long_puts_targets_above_and_stops_below() {
    let bracket = two_row()
        .resolve(Side::Buy, dec(1000), dec(2), Decimal::ONE)
        .expect("valid");
    let parts: Vec<_> = bracket.parts().copied().collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].quantity, Some(Decimal::ONE));
    assert_eq!(parts[0].take_profit, Some(dec(1080)), "eighty ticks up");
    assert_eq!(parts[0].stop_loss, Some(dec(960)), "forty ticks down");
    assert_eq!(parts[1].take_profit, Some(dec(1020)));
    assert_eq!(parts[1].stop_loss, Some(dec(975)));
}

#[test]
fn a_short_mirrors_every_level() {
    let bracket = two_row()
        .resolve(Side::Sell, dec(1000), dec(2), Decimal::ONE)
        .expect("valid");
    let parts: Vec<_> = bracket.parts().copied().collect();
    assert_eq!(parts[0].take_profit, Some(dec(920)), "eighty ticks down");
    assert_eq!(parts[0].stop_loss, Some(dec(1040)), "forty ticks up");
    assert_eq!(parts[1].take_profit, Some(dec(980)));
    assert_eq!(parts[1].stop_loss, Some(dec(1025)));
}

#[test]
fn the_tick_is_the_instruments_own_and_not_a_whole_point() {
    // A two-decimal instrument: one tick is 0.01, so forty ticks is 0.40.
    let bracket = two_row()
        .resolve(
            Side::Buy,
            Decimal::new(10_000, 2),
            dec(2),
            Decimal::new(1, 2),
        )
        .expect("valid");
    let parts: Vec<_> = bracket.parts().copied().collect();
    assert_eq!(parts[0].stop_loss, Some(Decimal::new(9_960, 2)));
    assert_eq!(parts[0].take_profit, Some(Decimal::new(10_080, 2)));
}

#[test]
fn the_last_row_takes_the_rounding_so_nothing_is_left_naked() {
    let thirds = OrderStrategy {
        name: "thirds".to_owned(),
        rows: vec![
            StrategyRow {
                share_percent: Decimal::new(3333, 2),
                gain_ticks: Some(10),
                loss_ticks: Some(10),
                gain_points: None,
                loss_points: None,
            },
            StrategyRow {
                share_percent: Decimal::new(3333, 2),
                gain_ticks: Some(20),
                loss_ticks: Some(10),
                gain_points: None,
                loss_points: None,
            },
            StrategyRow {
                share_percent: Decimal::new(3334, 2),
                gain_ticks: Some(30),
                loss_ticks: Some(10),
                gain_points: None,
                loss_points: None,
            },
        ],
    };
    let bracket = thirds
        .resolve(Side::Buy, dec(1000), dec(3), Decimal::ONE)
        .expect("valid");
    let covered: Decimal = bracket
        .parts()
        .filter_map(|part| part.quantity)
        .sum::<Decimal>();
    assert_eq!(covered, dec(3), "every contract is covered: {bracket:?}");
}

#[test]
fn a_runner_row_may_carry_a_stop_and_no_target() {
    let runner = OrderStrategy {
        name: "runner".to_owned(),
        rows: vec![
            StrategyRow {
                share_percent: dec(50),
                gain_ticks: Some(20),
                loss_ticks: Some(20),
                gain_points: None,
                loss_points: None,
            },
            StrategyRow {
                share_percent: dec(50),
                gain_ticks: None,
                loss_ticks: Some(20),
                gain_points: None,
                loss_points: None,
            },
        ],
    };
    let bracket = runner
        .resolve(Side::Buy, dec(1000), dec(2), Decimal::ONE)
        .expect("valid");
    let parts: Vec<_> = bracket.parts().copied().collect();
    assert_eq!(parts[1].take_profit, None, "the runner has no target");
    assert_eq!(parts[1].stop_loss, Some(dec(980)), "but it is protected");
}

#[test]
fn the_shares_must_add_up_and_say_so_when_they_do_not() {
    let mut strategy = two_row();
    strategy.rows[1].share_percent = dec(40);
    assert_eq!(
        strategy.validate(),
        Err(StrategyError::SharesDoNotSumToWhole(dec(90)))
    );
    assert_eq!(
        strategy.resolve(Side::Buy, dec(1000), dec(2), Decimal::ONE),
        Err(StrategyError::SharesDoNotSumToWhole(dec(90))),
        "and resolving refuses for the same reason"
    );
}

#[test]
fn a_row_that_protects_nothing_is_refused() {
    let mut strategy = two_row();
    strategy.rows[1].gain_ticks = None;
    strategy.rows[1].loss_ticks = None;
    assert_eq!(strategy.validate(), Err(StrategyError::RowProtectsNothing));
}

#[test]
fn a_fifth_row_is_refused_before_it_reaches_the_simulator() {
    let row = StrategyRow {
        share_percent: dec(20),
        gain_ticks: Some(10),
        loss_ticks: Some(10),
        gain_points: None,
        loss_points: None,
    };
    let strategy = OrderStrategy {
        name: "five".to_owned(),
        rows: vec![row.clone(), row.clone(), row.clone(), row.clone(), row],
    };
    assert_eq!(strategy.validate(), Err(StrategyError::TooManyRows));
}

#[test]
fn an_empty_strategy_is_refused() {
    let strategy = OrderStrategy {
        name: "nothing".to_owned(),
        rows: Vec::new(),
    };
    assert_eq!(strategy.validate(), Err(StrategyError::Empty));
}

#[test]
fn each_edit_changes_only_what_it_names() {
    let mut strategy = two_row();
    let edits = [
        StrategyEdit::Rename("Scalp".to_owned()),
        StrategyEdit::SetShare {
            row: 0,
            percent: Decimal::new(33_335, 3),
        },
        StrategyEdit::SetLeg {
            row: 1,
            leg: Leg::TakeProfit,
            points: None,
        },
        StrategyEdit::SetLeg {
            row: 1,
            leg: Leg::StopLoss,
            points: Some(dec(7)),
        },
    ];
    for edit in edits {
        assert_eq!(strategy.apply(edit.clone()), Ok(()), "{edit:?}");
    }
    assert_eq!(strategy.name, "Scalp");
    assert_eq!(
        strategy.rows[0].share_percent,
        Decimal::new(3334, 2),
        "a share keeps two decimals"
    );
    assert_eq!(
        strategy.rows[0].gain_ticks,
        Some(80),
        "row 0 legs untouched"
    );
    assert_eq!(strategy.rows[1].gain_ticks, None);
    assert_eq!(strategy.rows[1].loss_points, Some(dec(7)));
    assert_eq!(strategy.rows[1].loss_ticks, None, "never both");
    assert_eq!(
        strategy.rows[1].share_percent,
        dec(50),
        "row 1 share untouched"
    );
}

#[test]
fn rows_are_added_up_to_the_limit_and_removed_by_index() {
    let mut strategy = two_row();
    strategy
        .apply(StrategyEdit::AddRow(None))
        .expect("third row");
    assert_eq!(strategy.rows.len(), 3);
    strategy
        .apply(StrategyEdit::AddRow(None))
        .expect("fourth row");
    assert_eq!(
        strategy.apply(StrategyEdit::AddRow(None)),
        Err(StrategyEditError::RowLimit)
    );
    assert_eq!(strategy.rows.len(), MAX_ROWS);
    let last = strategy.rows[3].clone();
    strategy.apply(StrategyEdit::RemoveRow(0)).expect("remove");
    assert_eq!(strategy.rows.len(), 3);
    assert_eq!(strategy.rows[2], last, "later rows shift up");
}

#[test]
fn an_edit_outside_the_ladder_is_refused_and_changes_nothing() {
    let stop = |points| StrategyEdit::SetLeg {
        row: 0,
        leg: Leg::StopLoss,
        points: Some(points),
    };
    let share = |percent| StrategyEdit::SetShare { row: 0, percent };
    let cases = [
        (
            "share below zero",
            share(dec(-1)),
            StrategyEditError::ShareOutOfRange,
        ),
        (
            "share above whole",
            share(dec(101)),
            StrategyEditError::ShareOutOfRange,
        ),
        (
            "a zero distance",
            stop(Decimal::ZERO),
            StrategyEditError::DistanceOutOfRange,
        ),
        (
            "a distance past the limit",
            stop(MAX_LEG_POINTS + Decimal::ONE),
            StrategyEditError::DistanceOutOfRange,
        ),
        (
            "share on a missing row",
            StrategyEdit::SetShare {
                row: 2,
                percent: dec(10),
            },
            StrategyEditError::NoSuchRow,
        ),
        (
            "a leg on a missing row",
            StrategyEdit::SetLeg {
                row: 2,
                leg: Leg::TakeProfit,
                points: Some(dec(5)),
            },
            StrategyEditError::NoSuchRow,
        ),
        (
            "remove a missing row",
            StrategyEdit::RemoveRow(2),
            StrategyEditError::NoSuchRow,
        ),
    ];
    for (name, edit, refused) in cases {
        let mut strategy = two_row();
        assert_eq!(strategy.apply(edit), Err(refused), "{name}");
        assert_eq!(strategy, two_row(), "{name} leaves the strategy as it was");
    }
    for edge in [
        share(Decimal::ZERO),
        share(Decimal::ONE_HUNDRED),
        stop(MAX_LEG_POINTS),
    ] {
        assert_eq!(
            two_row().apply(edge.clone()),
            Ok(()),
            "{edge:?} is the edge, not past it"
        );
    }
}

#[test]
fn a_points_plan_rests_as_many_points_away_on_any_tick() {
    let mut points = OrderStrategy::starter(0, Some(Decimal::ONE));
    for leg in [Leg::StopLoss, Leg::TakeProfit] {
        let edit = StrategyEdit::leg_typed(0, leg, "100").expect("a number");
        points.apply(edit).expect("in range");
    }
    let ticks = OrderStrategy::starter(0, None);
    for tick in [1, 5] {
        let levels = |plan: &OrderStrategy| {
            let bracket = plan.resolve(Side::Buy, dec(1000), dec(1), dec(tick));
            let bracket = bracket.expect("resolves");
            let part = bracket.parts().next().expect("one exit");
            (part.stop_loss, part.take_profit)
        };
        assert_eq!(levels(&points), (Some(dec(900)), Some(dec(1100))), "{tick}");
        let away = 20 * tick;
        let saved = (Some(dec(1000 - away)), Some(dec(1000 + away)));
        assert_eq!(levels(&ticks), saved, "a tick plan is unmoved at {tick}");
    }
}

#[test]
fn a_box_reads_as_points_no_leg_or_nothing() {
    let typed = |text| StrategyEdit::leg_typed(0, Leg::StopLoss, text);
    let leg = |points| {
        Some(StrategyEdit::SetLeg {
            row: 0,
            leg: Leg::StopLoss,
            points,
        })
    };
    assert_eq!(typed(" 12.5 "), leg(Some(Decimal::new(125, 1))));
    assert_eq!(typed(""), leg(None));
    assert_eq!(typed("-"), None);
    assert_eq!(typed("0"), None);
}
