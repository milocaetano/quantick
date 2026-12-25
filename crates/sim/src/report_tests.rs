use super::*;
use std::sync::atomic::{AtomicI64, Ordering};

fn trade(side: Side, pnl: i64) -> ClosedTrade {
    // Each call is a position of its own: its own opening time.
    static OPENED: AtomicI64 = AtomicI64::new(0);
    let opened = OPENED.fetch_add(1, Ordering::Relaxed);
    ClosedTrade {
        pnl_points: Decimal::from(pnl),
        ..ClosedTrade::new(
            side,
            Decimal::ONE,
            Decimal::ONE_HUNDRED,
            Decimal::ONE_HUNDRED + Decimal::from(pnl),
            opened,
            opened + 1,
        )
    }
}

/// A trade with everything the extended metrics read.
fn full(
    side: Side,
    pnl: i64,
    opened_ms: i64,
    closed_ms: i64,
    mae: Option<i64>,
    mfe: Option<i64>,
    reason: ExitReason,
) -> ClosedTrade {
    ClosedTrade {
        pnl_points: Decimal::from(pnl),
        exit_reason: reason,
        entry_agg_id: Some(1),
        exit_agg_id: Some(2),
        mae_points: mae.map(Decimal::from),
        mfe_points: mfe.map(Decimal::from),
        ..ClosedTrade::new(
            side,
            Decimal::ONE,
            Decimal::ONE_HUNDRED,
            Decimal::ONE_HUNDRED + Decimal::from(pnl),
            opened_ms,
            closed_ms,
        )
    }
}

#[test]
fn an_empty_history_reports_zeros_and_no_fake_ratios() {
    let report = PerformanceReport::from_trades(&[]);
    assert_eq!(report.trades, 0);
    assert_eq!(report.net_points, Decimal::ZERO);
    assert_eq!(report.win_rate_pct, None);
    assert_eq!(report.loss_rate_pct, None);
    assert_eq!(report.profit_factor, None);
    assert_eq!(report.payoff_ratio, None);
    assert_eq!(report.expectancy_points, None);
    assert_eq!(report.avg_win, None);
    assert_eq!(report.avg_loss, None);
    assert_eq!(report.max_drawdown_points, Decimal::ZERO);
    assert_eq!(report.max_drawdown_span, None);
    assert_eq!(report.max_runup_points, Decimal::ZERO);
    assert_eq!(report.recovery_factor, None);
    assert_eq!(report.stddev_points, None);
    assert_eq!(report.avg_duration_ms, None);
    assert_eq!(report.median_duration_ms, None);
    assert_eq!(report.by_exit_reason, Vec::new());
    assert_eq!(report.long, SideReport::default());
}

#[test]
fn a_known_sequence_produces_the_hand_computed_metrics() {
    let trades = [
        trade(Side::Buy, 10),
        trade(Side::Sell, -5),
        trade(Side::Buy, 2),
        trade(Side::Sell, -12),
    ];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!(report.trades, 4);
    assert_eq!(report.wins, 2);
    assert_eq!(report.losses, 2);
    assert_eq!(report.scratches, 0);
    assert_eq!(report.long_trades, 2);
    assert_eq!(report.short_trades, 2);
    assert_eq!(report.net_points, Decimal::from(-5));
    assert_eq!(report.gross_profit, Decimal::from(12));
    assert_eq!(report.gross_loss, Decimal::from(17));
    assert_eq!(report.win_rate_pct, Some(Decimal::from(50)));
    assert_eq!(report.loss_rate_pct, Some(Decimal::from(50)));
    assert_eq!(
        report.profit_factor,
        Some(Decimal::from(12) / Decimal::from(17))
    );
    // Equity walks 10, 5, 7, -5; the peak of 10 to the trough of -5.
    assert_eq!(report.max_drawdown_points, Decimal::from(15));
    assert_eq!(report.max_drawdown_span, Some((1, 4)));
    assert_eq!(report.max_runup_points, Decimal::from(10));
    assert_eq!(
        report.recovery_factor,
        Some(Decimal::from(-5) / Decimal::from(15))
    );
    assert_eq!(report.largest_win, Decimal::from(10));
    assert_eq!(report.largest_loss, Decimal::from(12));
    assert_eq!(report.avg_win, Some(Decimal::from(6)));
    assert_eq!(report.avg_loss, Some(Decimal::from(17) / Decimal::from(2)));
    assert_eq!(
        report.payoff_ratio,
        Some(Decimal::from(6) / (Decimal::from(17) / Decimal::from(2)))
    );
    assert_eq!(
        report.expectancy_points,
        Some(Decimal::from(-5) / Decimal::from(4))
    );
}

#[test]
fn the_extended_fixture_matches_the_hand_computation() {
    // Close order: W +10, W +2, L -5, L -12, scratch, W +6.
    let minute = 60_000i64;
    let trades = [
        full(
            Side::Buy,
            10,
            1,
            1 + minute,
            Some(2),
            Some(12),
            ExitReason::TakeProfit,
        ),
        full(
            Side::Buy,
            2,
            2,
            2 + minute / 2,
            Some(1),
            Some(4),
            ExitReason::Manual,
        ),
        full(
            Side::Sell,
            -5,
            3,
            3 + 2 * minute,
            Some(6),
            Some(1),
            ExitReason::StopLoss,
        ),
        full(
            Side::Sell,
            -12,
            4,
            4 + 4 * minute,
            Some(14),
            None,
            ExitReason::StopLoss,
        ),
        full(
            Side::Buy,
            0,
            5,
            5 + minute / 6,
            Some(3),
            Some(3),
            ExitReason::Manual,
        ),
        full(
            Side::Buy,
            6,
            6,
            6 + minute / 3,
            None,
            Some(8),
            ExitReason::Reversal,
        ),
    ];
    let report = PerformanceReport::from_trades(&trades);

    assert_eq!(report.trades, 6);
    assert_eq!((report.wins, report.losses, report.scratches), (3, 2, 1));
    assert_eq!(report.net_points, Decimal::ONE);
    assert_eq!(report.max_consecutive_wins, 2, "W W then broken by a loss");
    assert_eq!(report.max_consecutive_losses, 2);

    // Equity: 10, 12, 7, -5, -5, 1 → peak 12 at k=2, trough -5 at k=4.
    assert_eq!(report.max_drawdown_points, Decimal::from(17));
    assert_eq!(report.max_drawdown_span, Some((2, 4)));
    assert_eq!(report.max_runup_points, Decimal::from(12));
    assert_eq!(
        report.recovery_factor,
        Some(Decimal::ONE / Decimal::from(17))
    );

    // Durations: 60, 30, 120, 240, 10, 20 seconds.
    assert_eq!(report.avg_duration_ms, Some(80_000));
    assert_eq!(report.median_duration_ms, Some(45_000), "(30s + 60s) / 2");
    assert_eq!(
        report.avg_win_duration_ms,
        Some(36_666),
        "(60s + 30s + 20s) / 3, rounded toward zero"
    );
    assert_eq!(report.avg_loss_duration_ms, Some(180_000));

    // Winners' MAE: 2 and 1 known, the +6 winner did not record one.
    assert_eq!(report.winners_with_mae, 2);
    assert_eq!(
        report.avg_winner_mae_points,
        Some(Decimal::from(3) / Decimal::from(2))
    );
    // Losers' MFE: only the -5 loser recorded one.
    assert_eq!(report.losers_with_mfe, 1);
    assert_eq!(report.avg_loser_mfe_points, Some(Decimal::ONE));

    // Long side: +10, +2, 0, +6 → 4 trades, 3 wins, 1 scratch.
    assert_eq!(report.long.trades, 4);
    assert_eq!(report.long.net_points, Decimal::from(18));
    assert_eq!(report.long.win_rate_pct, Some(Decimal::from(75)));
    assert_eq!(report.long.profit_factor, None, "no long losses");
    assert_eq!(report.long.avg_win, Some(Decimal::from(6)));
    assert_eq!(report.long.avg_loss, None);
    assert_eq!(
        report.long.expectancy_points,
        Some(Decimal::from(18) / Decimal::from(4))
    );
    // Short side: -5, -12.
    assert_eq!(report.short.trades, 2);
    assert_eq!(report.short.net_points, Decimal::from(-17));
    assert_eq!(report.short.win_rate_pct, Some(Decimal::ZERO));
    assert_eq!(report.short.profit_factor, Some(Decimal::ZERO));
    assert_eq!(
        report.short.expectancy_points,
        Some(Decimal::from(-17) / Decimal::from(2))
    );

    // Exit reasons in fixed order, empty ones skipped.
    assert_eq!(
        report.by_exit_reason,
        vec![
            ReasonReport {
                reason: ExitReason::StopLoss,
                exits: 2,
                net_points: Decimal::from(-17),
            },
            ReasonReport {
                reason: ExitReason::TakeProfit,
                exits: 1,
                net_points: Decimal::from(10),
            },
            ReasonReport {
                reason: ExitReason::Manual,
                exits: 2,
                net_points: Decimal::from(2),
            },
            ReasonReport {
                reason: ExitReason::Reversal,
                exits: 1,
                net_points: Decimal::from(6),
            },
        ]
    );

    // Sample stddev of {10, 2, -5, -12, 0, 6}: variance 11118/180,
    // sqrt ≈ 7.859176, rounded to four places.
    assert_eq!(report.stddev_points, Some(Decimal::new(78_592, 4)));
}

#[test]
fn fees_turn_gross_into_net_and_a_thin_win_into_a_loss() {
    let mut thin = trade(Side::Buy, 1);
    thin.fees_points = Decimal::from(2);
    let mut clear = trade(Side::Sell, 10);
    clear.fees_points = Decimal::from(2);
    let report = PerformanceReport::from_trades(&[thin, clear]);
    assert_eq!(report.gross_points(), Decimal::from(11));
    assert_eq!(report.fees_points, Decimal::from(4));
    assert_eq!(report.net_points, Decimal::from(7));
    assert_eq!(
        (report.wins, report.losses),
        (1, 1),
        "1 won, 2 paid: a loss"
    );
    assert_eq!(report.largest_loss, Decimal::ONE);
    assert_eq!(report.long.net_points, Decimal::from(-1));
}

#[test]
fn a_scratch_breaks_both_streaks() {
    let trades = [
        trade(Side::Buy, 4),
        trade(Side::Buy, 0),
        trade(Side::Buy, 5),
        trade(Side::Buy, 6),
    ];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!(
        report.max_consecutive_wins, 2,
        "the scratch broke the first run"
    );
    assert_eq!(report.max_consecutive_losses, 0);
}

#[test]
fn all_winners_leave_profit_factor_undefined_not_infinite() {
    let trades = [trade(Side::Buy, 3), trade(Side::Buy, 4)];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!(report.profit_factor, None);
    assert_eq!(report.payoff_ratio, None, "no losses to pay off against");
    assert_eq!(report.win_rate_pct, Some(Decimal::ONE_HUNDRED));
    assert_eq!(report.max_drawdown_points, Decimal::ZERO);
    assert_eq!(report.max_drawdown_span, None);
    assert_eq!(report.recovery_factor, None, "no drawdown to recover from");
}

#[test]
fn a_scratch_counts_as_a_trade_but_not_as_a_win() {
    let trades = [trade(Side::Buy, 0), trade(Side::Buy, 4)];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!(report.trades, 2);
    assert_eq!(report.wins, 1);
    assert_eq!(report.scratches, 1);
    assert_eq!(report.win_rate_pct, Some(Decimal::from(50)));
}

#[test]
fn a_single_trade_has_no_stddev_but_has_durations() {
    let trades = [full(
        Side::Buy,
        7,
        1_000,
        31_000,
        Some(1),
        Some(9),
        ExitReason::Manual,
    )];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!(report.stddev_points, None, "one sample has no spread");
    assert_eq!(report.avg_duration_ms, Some(30_000));
    assert_eq!(report.median_duration_ms, Some(30_000));
}

/// A free exit of a short opened at `opened_ms`, `quantity` out at `price`.
fn short_exit(quantity: i64, price: i64, opened_ms: i64, closed_ms: i64) -> ClosedTrade {
    ClosedTrade::new(
        Side::Sell,
        Decimal::from(quantity),
        Decimal::from(170_000),
        Decimal::from(price),
        opened_ms,
        closed_ms,
    )
}

#[test]
fn partial_exits_count_once_while_the_curve_still_walks_each() {
    // Down 100 on the first contract out, up 300 on the other two: one win.
    let trades = [
        short_exit(1, 170_100, 0, 10_000),
        short_exit(2, 169_850, 0, 40_000),
    ];
    let report = PerformanceReport::from_trades(&trades);
    assert_eq!((report.trades, report.wins, report.losses), (1, 1, 0));
    assert_eq!(report.short_trades, 1);
    assert_eq!(report.net_points, Decimal::from(200));
    assert_eq!(report.gross_loss, Decimal::ZERO);
    assert_eq!(report.expectancy_points, Some(Decimal::from(200)));
    assert_eq!(report.avg_duration_ms, Some(40_000));
    assert_eq!(report.max_consecutive_wins, 1);
    assert_eq!(report.stddev_points, None);
    assert_eq!(report.max_drawdown_points, Decimal::from(100));
    assert_eq!(report.max_runup_points, Decimal::from(300));
    assert_eq!(report.by_exit_reason[0].exits, 2);
}

#[test]
fn grouping_changes_no_total_and_no_drawdown() {
    let joined = [short_exit(2, 169_850, 0, 10), short_exit(1, 170_200, 0, 20)];
    let apart = [short_exit(2, 169_850, 0, 10), short_exit(1, 170_200, 1, 20)];
    let joined = PerformanceReport::from_trades(&joined);
    let apart = PerformanceReport::from_trades(&apart);
    assert_eq!((joined.trades, apart.trades), (1, 2));
    assert_eq!(joined.net_points, apart.net_points);
    assert_eq!(joined.max_drawdown_points, apart.max_drawdown_points);
}

/// The drawdown's tie rules: equity back at its high does not move the
/// peak, and an equally deep later fall does not replace the first.
#[test]
fn drawdown_ties_keep_the_first_peak_and_the_first_trough() {
    type Case = (&'static [i64], i64, Option<(u64, u64)>);
    let cases: [Case; 5] = [
        (&[10, -5, 5, -5], 5, Some((1, 2))),
        (&[10, -5, 5, -6], 6, Some((1, 4))),
        (&[-3, -4], 7, Some((0, 2))),
        (&[5, 0, 5], 0, None),
        (&[], 0, None),
    ];
    for (points, depth, span) in cases {
        let trades: Vec<ClosedTrade> = points.iter().map(|&p| trade(Side::Buy, p)).collect();
        let report = PerformanceReport::from_trades(&trades);
        assert_eq!(
            report.max_drawdown_points,
            Decimal::from(depth),
            "{points:?}"
        );
        assert_eq!(report.max_drawdown_span, span, "{points:?}");
    }
}
