use quantick_engine::Side;
use quantick_plugin_protocol::PluginToHostMsg as Out;

use super::*;

fn print(ms: i64) -> Trade {
    Trade {
        agg_id: 1,
        timestamp_ms: ms,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn prints(times: &[i64]) -> Vec<Trade> {
    times.iter().map(|&ms| print(ms)).collect()
}

fn connected() -> Mt5Event {
    Mt5Event::Status(Mt5Status::Connected {
        symbol: "WIN$N".to_owned(),
        broker_symbol: "WINQ26".to_owned(),
        tape: TapeKind::Trades,
        book_levels: None,
        rates: false,
        history_paging: true,
        deal_counter: false,
        digits: 0,
    })
}

/// The times of every print a frame puts on the live path.
fn live(out: &[Out]) -> Vec<i64> {
    out.iter()
        .filter_map(|message| match message {
            Out::TradesBatch { trades, .. } => Some(trades),
            _ => None,
        })
        .flatten()
        .map(|trade| trade.timestamp_ms)
        .collect()
}

fn recovered(out: &[Out]) -> Vec<i64> {
    out.iter()
        .filter_map(|message| match message {
            Out::RecoveredTrades { trades, .. } => Some(trades),
            _ => None,
        })
        .flatten()
        .map(|trade| trade.timestamp_ms)
        .collect()
}

fn gap(out: &[Out]) -> Option<(i64, i64)> {
    out.iter().find_map(|message| match message {
        Out::TapeGap { from_ms, to_ms, .. } => Some((*from_ms, *to_ms)),
        _ => None,
    })
}

fn page(out: &[Out]) -> Vec<i64> {
    match out.last() {
        Some(Out::HistoryPrepended { trades, .. }) => {
            trades.iter().map(|trade| trade.timestamp_ms).collect()
        }
        other => panic!("no page: {other:?}"),
    }
}

/// A symbol whose first session sent 10, 20, 20.
fn charted() -> Symbol {
    let mut symbol = Symbol::new("WIN$N");
    symbol.on_event(connected());
    symbol.on_event(Mt5Event::Backfilled(prints(&[10, 20])));
    symbol.on_event(Mt5Event::Live(print(20)));
    symbol
}

#[test]
fn a_reconnect_never_replays_recovered_prints_as_live() {
    struct Row {
        what: &'static str,
        block: &'static [i64],
        gap: Option<(i64, i64)>,
        recovered: &'static [i64],
        then: &'static [i64],
        live: &'static [i64],
    }
    let rows = [
        Row {
            what: "the block holds prints nobody saw",
            block: &[10, 20, 20, 30, 40],
            gap: None,
            recovered: &[30, 40],
            then: &[50],
            live: &[50],
        },
        Row {
            what: "the block starts after the chart's last print",
            block: &[90, 95],
            gap: Some((20, 90)),
            recovered: &[90, 95],
            then: &[96],
            live: &[96],
        },
        Row {
            what: "one more print of the newest millisecond",
            block: &[20, 20, 20],
            gap: None,
            recovered: &[20],
            then: &[21],
            live: &[21],
        },
        Row {
            what: "nothing new, and the live tape repeats what was sent",
            block: &[10, 20],
            gap: None,
            recovered: &[],
            then: &[15, 20, 20, 25],
            live: &[20, 25],
        },
    ];
    for row in rows {
        let mut symbol = charted();
        symbol.on_event(connected());
        let out = symbol.on_event(Mt5Event::Backfilled(prints(row.block)));
        assert_eq!(gap(&out), row.gap, "{}", row.what);
        assert_eq!(recovered(&out), row.recovered, "{}", row.what);
        assert!(live(&out).is_empty(), "{}", row.what);
        assert!(
            !out.iter().any(|m| matches!(m, Out::TapeBackfill { .. })),
            "{}",
            row.what
        );
        let sent: Vec<i64> = (row.then.iter())
            .flat_map(|&ms| live(&symbol.on_event(Mt5Event::Live(print(ms)))))
            .collect();
        assert_eq!(sent, row.live, "{}", row.what);
    }
}

#[test]
fn opening_slices_answer_load_older_in_whole_milliseconds() {
    let mut symbol = charted();
    for (slice, remaining) in [(&[5, 6, 6, 7][..], 1), (&[1, 2][..], 0)] {
        let out = symbol.on_event(Mt5Event::OpeningPage {
            trades: prints(slice),
            remaining: Some(remaining),
        });
        assert!(out.is_empty(), "nothing is prepended unasked");
    }
    assert_eq!(page(&symbol.load_older(1, 10, 2)), [6, 6, 7]);
    assert_eq!(page(&symbol.load_older(2, 6, 100)), [1, 2, 5]);
}

#[test]
fn every_load_older_is_answered_exactly_once() {
    let mut idle = Symbol::new("WIN$N");
    assert!(page(&idle.load_older(1, 10, 5)).is_empty(), "no bridge");

    let mut symbol = charted();
    assert!(
        symbol.load_older(2, 10, 5).is_empty(),
        "the bridge was asked"
    );
    assert!(
        page(&symbol.load_older(3, 10, 5)).is_empty(),
        "one in flight"
    );
    let out = symbol.on_event(Mt5Event::HistoryPage {
        trades: prints(&[8, 9]),
        exhausted: true,
        scanned_to_utc_ms: Some(7),
    });
    assert!(matches!(
        &out[0],
        Out::SymbolCapabilities { capabilities, .. }
            if !capabilities.history_paging && capabilities.history_retention_reached
    ));
    assert_eq!(page(&out), [8, 9]);

    let mut lost = charted();
    assert!(lost.load_older(4, 10, 5).is_empty());
    let out = lost.on_event(Mt5Event::Status(Mt5Status::Lost {
        reason: "eof".to_owned(),
    }));
    assert!(page(&out).is_empty(), "the session ended holding it");
}

#[test]
fn backfill_frames_never_split_a_millisecond_and_only_the_last_is_whole() {
    let mut times = vec![1; wire::PRINTS_PER_FRAME - 1];
    times.extend([2, 2, 3]);
    let frames = wire::backfill("WIN$N", &prints(&times));
    let shape: Vec<(usize, bool)> = frames
        .iter()
        .map(|frame| match frame {
            Out::TapeBackfill {
                trades, complete, ..
            } => (trades.len(), *complete),
            other => panic!("not a backfill: {other:?}"),
        })
        .collect();
    assert_eq!(shape, [(wire::PRINTS_PER_FRAME + 1, false), (1, true)]);
}

#[test]
fn candles_are_the_bridges_block_cut_at_before_ms() {
    let bar = |open_time| Bar {
        open_time,
        close_time: open_time + 59_999,
        open: Decimal::ONE,
        high: Decimal::from(3),
        low: Decimal::ONE,
        close: Decimal::TWO,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 0,
    };
    let mut symbol = charted();
    let out = symbol.on_event(Mt5Event::Rates {
        interval_ms: 60_000,
        bars: vec![bar(0), bar(60_000)],
        partial: true,
    });
    assert!(matches!(
        &out[..],
        [Out::SymbolCapabilities { capabilities, .. }] if capabilities.ohlcv_history
    ));
    // A day asked of a bridge that pushed only minutes is answered in minutes.
    let out = symbol.candles(CandleRequest {
        request_id: 3,
        symbol: "WIN$N".to_owned(),
        interval_ms: 86_400_000,
        span_ms: 86_400_000,
        before_ms: Some(60_000),
    });
    assert!(matches!(
        &out[..],
        [Out::OhlcvHistory { request_id: 3, interval_ms: 60_000, candles, is_last: true, incomplete: true, .. }]
            if candles.len() == 1 && candles[0].open_time_ms == 0 && candles[0].volume == Decimal::TWO
    ));
}
