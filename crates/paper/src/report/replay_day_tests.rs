use quantick_engine::Side;
use quantick_sim::history::TradeRefs;
use quantick_trading::ExitReason;
use rust_decimal::Decimal;

use super::*;

/// 2026-03-16 22:00 UTC: a day that crosses the local midnight of UTC-3.
const DAY: i64 = 1_773_698_400_000;
const HOUR: i64 = 3_600_000;

fn trade(opened_ms: i64, points: i64) -> ClosedTrade {
    ClosedTrade {
        side: Side::Buy,
        quantity: Decimal::ONE,
        entry_price: Decimal::from(1_000),
        exit_price: Decimal::from(1_000 + points),
        opened_ms,
        closed_ms: opened_ms + 1_000,
        pnl_points: Decimal::from(points),
        fees_points: Decimal::ZERO,
        exit_reason: ExitReason::Manual,
        entry_agg_id: None,
        exit_agg_id: None,
        mae_points: None,
        mfe_points: None,
    }
}

fn file(name: &str) -> Option<SessionKey> {
    SessionKey::parse(&format!("SYN/{name}.csv"))
}

fn saved(session: &str, source: SessionSource, opened_ms: i64) -> HistoryRow {
    let trade = trade(opened_ms, 5);
    HistoryRow {
        symbol: "SYN".to_owned(),
        source: Some(source),
        trade_ref: TradeRefs::default().next(&trade),
        trade,
        session: file(session),
        tags: Vec::new(),
    }
}

#[test]
fn the_day_counts_this_runs_trades_by_their_times() {
    let closes = [
        trade(DAY - HOUR, 900),
        trade(DAY + HOUR, -40),
        trade(DAY + 6 * HOUR, 100),
        trade(DAY + 7 * HOUR, 25),
    ];
    let at = |name: &str, trade: &ClosedTrade| {
        file(name).map(|session| JournaledTrade {
            session,
            trade: TradeRefs::default().next(trade),
        })
    };
    // The first was taken on the joined previous day, the last before a rewind.
    let filed = [
        at("run", &closes[0]),
        at("run", &closes[1]),
        at("run", &closes[2]),
        at("earlier", &closes[3]),
    ];
    let result = DayResult::count(file("run"), &closes, &filed, &[], DAY..=DAY + 8 * HOUR);
    assert_eq!((result.report.trades, result.report.wins), (2, 1));
    assert_eq!(result.report.net_points, Decimal::from(60));
    assert_eq!(result.report.largest_loss, Decimal::from(40));
    assert_eq!(result.closes, 4);

    let none = DayResult::count(None, &closes, &filed, &[], DAY..=DAY + 8 * HOUR);
    assert_eq!(none.report.trades, 0, "no file yet: nothing is this run's");
}

#[test]
fn a_day_is_repeated_when_another_replay_traded_inside_it() {
    use SessionSource::{Live, Replay};
    let inside = DAY + 3 * HOUR;
    for (why, run, row, repeated) in [
        ("only watched before", file("run"), None, false),
        (
            "this run's own file",
            file("run"),
            Some(saved("run", Replay, inside)),
            false,
        ),
        (
            "an earlier run",
            file("run"),
            Some(saved("old", Replay, inside)),
            true,
        ),
        (
            "rewound, nothing since",
            None,
            Some(saved("old", Replay, inside)),
            true,
        ),
        (
            "a live trade",
            file("run"),
            Some(saved("old", Live, inside)),
            false,
        ),
        (
            "another day",
            file("run"),
            Some(saved("old", Replay, DAY - 24 * HOUR)),
            false,
        ),
    ] {
        let rows: Vec<HistoryRow> = row.into_iter().collect();
        let result = DayResult::count(run, &[], &[], &rows, DAY..=DAY + 8 * HOUR);
        assert_eq!(result.repeated, repeated, "{why}");
    }
}
