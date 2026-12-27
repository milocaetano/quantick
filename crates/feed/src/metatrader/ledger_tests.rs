use rust_decimal::Decimal;

use super::*;

fn at(ms: i64) -> Trade {
    Trade {
        agg_id: u64::try_from(ms).expect("test times are positive"),
        timestamp_ms: ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

fn times(trades: &[Trade]) -> Vec<i64> {
    trades.iter().map(|t| t.timestamp_ms).collect()
}

#[test]
fn earlier_treats_none_as_no_opinion() {
    assert_eq!(earlier(None, None), None);
    assert_eq!(earlier(Some(5), None), Some(5));
    assert_eq!(earlier(None, Some(7)), Some(7));
    assert_eq!(earlier(Some(5), Some(7)), Some(5));
}

#[test]
fn an_empty_block_changes_nothing() {
    let mut ledger = TapeLedger::default();
    assert_eq!(ledger.history_block(Vec::new()), HistoryBlock::Empty);
    assert_eq!(ledger, TapeLedger::default());
}

#[test]
fn the_first_block_is_prepended_and_sets_the_paging_floor() {
    let mut ledger = TapeLedger::default();
    let block = ledger.history_block(vec![at(10), at(30), at(20)]);
    assert!(matches!(block, HistoryBlock::Opening(trades) if trades.len() == 3));
    assert_eq!(ledger.paging_floor_ms(), Some(10));
}

#[test]
fn reconnect_history_opens_a_refill_from_the_forwarded_seam() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(10), at(20), at(20)]);
    assert_eq!(ledger.forward(&at(30)), None);
    assert_eq!(ledger.forward(&at(30)), None);
    assert!(!ledger.session_lost());
    let HistoryBlock::Resumed { block, seam } = ledger.history_block(vec![at(20), at(30), at(40)])
    else {
        panic!("a second block is reconnect history");
    };
    assert_eq!(times(&block), [20, 30, 40], "the refill reads it whole");
    assert_eq!(
        seam,
        ResumeSeam {
            last_ms: 30,
            held_at_last: 2,
            oldest_ms: 10,
            oldest_id: None,
            last_id: None,
        }
    );
    // The refill owns the hole: no unknown-loss gap is owed any more.
    assert_eq!(ledger.forward(&at(50)), None);
}

#[test]
fn a_seeded_ledger_reads_the_first_block_as_reconnect_history() {
    let mut ledger = TapeLedger::default();
    let seam = ResumeSeam {
        last_ms: 500,
        held_at_last: 3,
        oldest_ms: 100,
        oldest_id: None,
        last_id: None,
    };
    ledger.seed(seam);
    assert_eq!(ledger.paging_floor_ms(), Some(100));
    assert!(matches!(
        ledger.history_block(vec![at(600)]),
        HistoryBlock::Resumed { seam: s, .. } if s == seam
    ));
    // A ledger with its own tape keeps it.
    ledger.seed(ResumeSeam {
        last_ms: 1,
        held_at_last: 1,
        oldest_ms: 1,
        oldest_id: None,
        last_id: None,
    });
    assert_eq!(ledger.seam(), seam);
}

/// Feeds `live` through the seam and returns which prints went through,
/// and the replay report the first of them carried.
fn screened(ledger: &mut TapeLedger, live: &[(i64, u64)]) -> (Vec<u64>, Option<LiveReplay>) {
    let mut passed = Vec::new();
    let mut report = None;
    for &(ms, id) in live {
        let trade = Trade {
            agg_id: id,
            ..at(ms)
        };
        if let LivePrint::New { replayed } = ledger.screen_live(&trade) {
            passed.push(id);
            report = report.or(replayed);
        }
    }
    (passed, report)
}

#[test]
fn a_short_reconnect_block_drops_the_live_replay_of_what_the_chart_holds() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(1_000)]);
    for ms in [3_000, 5_000, 5_000] {
        let _ = ledger.forward(&at(ms));
    }
    // The block stops at 3_000, short of the chart's 5_000.
    let _ = ledger.history_block(vec![at(1_000), at(3_000)]);
    let live = [
        (3_500, 1),
        (4_000, 2),
        (5_000, 3),
        (5_000, 4),
        (5_000, 5),
        (6_000, 6),
    ];
    let (passed, report) = screened(&mut ledger, &live);
    assert_eq!(passed, [5, 6], "the third print at 5_000 is new");
    assert_eq!(
        report,
        Some(LiveReplay {
            dropped: 4,
            last_ms: 5_000
        })
    );
    assert_eq!(
        screened(&mut ledger, &[(100, 7)]).0,
        [7],
        "the seam is gone once passed"
    );
}

#[test]
fn a_block_that_reaches_past_the_chart_leaves_the_live_tape_alone() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(1_000)]);
    let _ = ledger.forward(&at(5_000));
    let _ = ledger.history_block(vec![at(4_000), at(5_000), at(5_500)]);
    assert_eq!(
        screened(&mut ledger, &[(5_000, 1), (6_000, 2)]),
        (vec![1, 2], None)
    );
}

#[test]
fn a_block_ending_on_the_seam_counts_what_it_already_sent_there() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(1_000)]);
    let _ = ledger.forward(&at(5_000));
    let _ = ledger.forward(&at(5_000));
    // The block carries both held prints at 5_000: the next one is new.
    let _ = ledger.history_block(vec![at(5_000), at(5_000)]);
    assert_eq!(screened(&mut ledger, &[(5_000, 1)]).0, [1]);
}

#[test]
fn a_seeded_ledger_drops_the_live_replay_when_no_block_comes() {
    let mut ledger = TapeLedger::default();
    ledger.seed(ResumeSeam {
        last_ms: 500,
        held_at_last: 1,
        oldest_ms: 100,
        oldest_id: None,
        last_id: None,
    });
    assert_eq!(
        screened(&mut ledger, &[(400, 1), (500, 2), (500, 3)]),
        (
            vec![3],
            Some(LiveReplay {
                dropped: 2,
                last_ms: 500
            })
        )
    );
}

#[test]
fn a_first_session_screens_nothing() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(1_000)]);
    assert_eq!(screened(&mut ledger, &[(900, 1)]).0, [1]);
}

#[test]
fn a_lost_session_owes_a_gap_to_the_next_forwarded_trade() {
    let mut ledger = TapeLedger::default();
    assert_eq!(ledger.forward(&at(100)), None);
    assert!(!ledger.session_lost(), "no page was outstanding");
    let gap = ledger.forward(&at(250)).expect("the gap is owed");
    let span = gap.gap.expect("a forward gap");
    assert_eq!((span.from_ms, span.to_ms), (100, 250));
    // Paid once.
    assert_eq!(ledger.forward(&at(260)), None);
}

#[test]
fn a_session_lost_before_any_trade_owes_no_gap() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.session_lost();
    assert_eq!(ledger.forward(&at(5)), None);
}

#[test]
fn an_outstanding_page_is_owed_by_whichever_ending_comes_first() {
    let mut ledger = TapeLedger::default();
    ledger.page_asked();
    assert!(ledger.session_lost(), "the lost session must answer it");
    assert!(!ledger.listener_ended(), "and only once");

    ledger.page_asked();
    assert!(ledger.listener_ended());
    assert!(!ledger.session_lost());
}

#[test]
fn a_page_reply_clears_the_debt_and_trims_the_overlap() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.forward(&at(1_000));
    ledger.page_asked();
    let Trimmed {
        older,
        overlap_dropped,
    } = ledger.history_page(vec![at(900), at(1_000), at(1_100)], None);
    assert_eq!(times(&older), [900]);
    assert_eq!(overlap_dropped, 2);
    assert_eq!(ledger.paging_floor_ms(), Some(900));
    assert!(!ledger.listener_ended(), "the reply paid the debt");
}

#[test]
fn an_empty_page_still_moves_the_floor_to_where_the_search_reached() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.forward(&at(1_000));
    let trimmed = ledger.history_page(Vec::new(), Some(400));
    assert!(trimmed.older.is_empty());
    assert_eq!(ledger.paging_floor_ms(), Some(400));
}

#[test]
fn opening_slices_fill_a_first_session_and_are_refused_after_a_reconnect() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(500), at(600)]);
    let OpeningSlice::Prepend {
        older,
        overlap_dropped,
    } = ledger.opening_slice(vec![at(300), at(500)])
    else {
        panic!("a first session keeps its slices");
    };
    assert_eq!(times(&older), [300]);
    assert_eq!(overlap_dropped, 1);
    assert_eq!(ledger.paging_floor_ms(), Some(300));

    // A reconnect re-sends the block: every later slice is already held.
    let _ = ledger.history_block(vec![at(600)]);
    assert_eq!(
        ledger.opening_slice(vec![at(100), at(200)]),
        OpeningSlice::AlreadyHeld { count: 2 }
    );
}

#[test]
fn an_opening_slice_leaves_an_outstanding_page_owed() {
    let mut ledger = TapeLedger::default();
    let _ = ledger.history_block(vec![at(500)]);
    ledger.page_asked();
    let _ = ledger.opening_slice(vec![at(100)]);
    assert!(
        ledger.listener_ended(),
        "the press is still owed its answer"
    );
}

fn block(interval_ms: i64, bars: usize, complete: bool) -> OhlcvBlock {
    let bar = quantick_engine::Bar {
        open_time: 0,
        close_time: interval_ms - 1,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::ONE,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    };
    OhlcvBlock {
        interval_ms,
        bars: vec![bar; bars],
        complete,
    }
}

#[test]
fn every_candle_block_moves_the_generation() {
    let mut shelf = CandleShelf::default();
    assert!(shelf.block().is_none());
    assert_eq!(shelf.generation(), 0);
    shelf.store(block(60_000, 0, false));
    assert_eq!(shelf.generation(), 1);
    shelf.store(block(60_000, 0, true));
    assert_eq!(shelf.generation(), 2);
    assert!(shelf.block().is_some_and(|held| held.complete));
}

#[test]
fn a_daily_block_sits_beside_the_minutes_and_answers_its_own_interval() {
    let mut shelf = CandleShelf::default();
    shelf.store(block(60_000, 3, true));
    assert_eq!(
        shelf.block_for(86_400_000).map(|held| held.interval_ms),
        Some(60_000),
        "no daily block yet: the minutes answer, tagged as minutes"
    );
    shelf.store(block(86_400_000, 2, true));
    assert_eq!(
        shelf.block_for(86_400_000).map(|held| held.interval_ms),
        Some(86_400_000)
    );
    assert_eq!(
        shelf.block_for(60_000).map(|held| held.interval_ms),
        Some(60_000),
        "the daily block replaced nothing"
    );
}

/// A terminal with no D1 history pushes an empty daily block. Answering a
/// daily chart with it would hide the minutes it can fold days from.
#[test]
fn an_empty_daily_block_falls_back_to_the_minutes() {
    let mut shelf = CandleShelf::default();
    shelf.store(block(60_000, 3, true));
    shelf.store(block(86_400_000, 0, true));
    assert_eq!(
        shelf
            .block_for(86_400_000)
            .map(|held| (held.interval_ms, held.bars.len())),
        Some((60_000, 3))
    );
}

/// Each request's answer has its own generation, moved only when that
/// answer changed: a daily block never tells a minute chart its base went
/// stale, and minutes standing in for days move both.
#[test]
fn a_block_moves_only_the_generations_whose_answer_it_changed() {
    let mut shelf = CandleShelf::default();
    shelf.store(block(60_000, 3, true));
    assert_eq!((shelf.generation(), shelf.daily_generation()), (1, 1));
    shelf.store(block(86_400_000, 2, true));
    assert_eq!(
        (shelf.generation(), shelf.daily_generation()),
        (1, 2),
        "the minute answer did not change"
    );
    shelf.store(block(60_000, 4, true));
    assert_eq!(
        (shelf.generation(), shelf.daily_generation()),
        (2, 2),
        "the daily answer is the daily block, which did not change"
    );
    shelf.store(block(86_400_000, 0, true));
    assert_eq!(
        (shelf.generation(), shelf.daily_generation()),
        (2, 3),
        "an empty daily block hands the daily answer back to the minutes"
    );
    shelf.store(block(86_400_000, 0, true));
    assert_eq!((shelf.generation(), shelf.daily_generation()), (2, 3));
}
