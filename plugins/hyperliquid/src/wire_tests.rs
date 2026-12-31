use super::*;

fn raw(tid: u64, timestamp_ms: i64, side: &str) -> RawTrade {
    RawTrade {
        coin: "BTC".to_owned(),
        side: side.to_owned(),
        price: "63000.5".to_owned(),
        size: "0.25".to_owned(),
        timestamp_ms,
        tid,
    }
}

#[test]
fn batch_is_sorted_and_sides_are_the_reported_aggressor() {
    let mut mapper = TradeMapper::new("btc");
    let batch = mapper.map_batch(vec![raw(3, 1_002, "A"), raw(1, 1_000, "B")]);
    assert!(batch.errors.is_empty());
    assert_eq!(batch.trades.len(), 2);
    assert_eq!(batch.trades[0].trade_id.as_deref(), Some("1"));
    assert_eq!(batch.trades[0].timestamp_ms, 1_000);
    assert_eq!(batch.trades[0].side, PluginTradeSide::Buy);
    assert_eq!(batch.trades[1].side, PluginTradeSide::Sell);
}

#[test]
fn overlap_is_deduplicated_by_time_and_tid() {
    let mut mapper = TradeMapper::new("BTC");
    assert_eq!(mapper.map_batch(vec![raw(7, 1_000, "B")]).trades.len(), 1);
    let overlap = mapper.map_batch(vec![raw(7, 1_000, "B"), raw(8, 1_001, "A")]);
    assert_eq!(overlap.duplicates, 1);
    assert_eq!(overlap.trades.len(), 1);
    assert_eq!(overlap.trades[0].trade_id.as_deref(), Some("8"));
}

#[test]
fn unseen_backwards_trade_is_labelled_stale() {
    let mut mapper = TradeMapper::new("BTC");
    mapper.map_batch(vec![raw(1, 2_000, "B")]);
    let late = mapper.map_batch(vec![raw(2, 1_999, "A")]);
    assert!(late.trades.is_empty());
    assert_eq!(late.stale, 1);
    assert_eq!(mapper.last_timestamp_ms(), Some(2_000));
}

#[test]
fn dedupe_storage_is_bounded_without_reordering_the_timeline() {
    let mut mapper = TradeMapper::with_seen_capacity("BTC", 2);
    mapper.map_batch(vec![
        raw(1, 1_000, "B"),
        raw(2, 1_001, "B"),
        raw(3, 1_002, "B"),
    ]);
    let expired_but_old = mapper.map_batch(vec![raw(1, 1_000, "B")]);
    assert_eq!(expired_but_old.stale, 1);
    assert!(expired_but_old.trades.is_empty());
}

#[test]
fn malformed_rows_do_not_hide_valid_neighbors() {
    let mut mapper = TradeMapper::new("BTC");
    let mut bad = raw(2, 1_001, "?");
    bad.price = "not-a-price".to_owned();
    let batch = mapper.map_batch(vec![raw(1, 1_000, "B"), bad, raw(3, 1_002, "A")]);
    assert_eq!(batch.trades.len(), 2);
    assert_eq!(batch.errors.len(), 1);
    assert!(matches!(batch.errors[0], TradeMapError::Side { .. }));
}

/// Only a connection whose first trades reach back to one already held proves
/// that none was lost. Each row is what one new connection delivers first,
/// after a tape that ended at trade 2, 1001 ms.
#[test]
fn a_new_connection_marks_loss_unless_it_overlaps_the_tape() {
    let rows = [
        ("overlap, then new", vec![vec![2, 3]], vec![None]),
        ("overlap only", vec![vec![2], vec![3]], vec![None, None]),
        (
            "no overlap",
            vec![vec![5], vec![6]],
            vec![Some(1_001), None],
        ),
        (
            "nothing yet, then new",
            vec![vec![], vec![5]],
            vec![None, Some(1_001)],
        ),
        (
            "an old row never held, repeated",
            vec![vec![0], vec![0, 5]],
            vec![None, Some(1_001)],
        ),
        ("one new trade twice", vec![vec![5, 5]], vec![Some(1_001)]),
    ];
    let page = |ids: &[u64]| {
        let at = |id: &u64| raw(*id, 999 + *id as i64, "B");
        ids.iter().map(at).collect::<Vec<_>>()
    };
    for (row, batches, expected) in rows {
        let mut mapper = TradeMapper::new("BTC");
        mapper.resume();
        let first = mapper.map_batch(page(&[1, 2]));
        assert!(first.losses.is_empty(), "{row}: a first connection");
        mapper.resume();
        let marks: Vec<_> = (batches.iter())
            .map(|ids| {
                let losses = mapper.map_batch(page(ids)).losses;
                losses.first().map(|gap| gap.from_ms)
            })
            .collect();
        assert_eq!(marks, expected, "{row}");
    }
}

/// A row that cannot be read marks the stretch between the trades around it,
/// once, and nothing else. Each batch is `(time, readable)`; the tape starts at
/// 10 ms.
#[test]
fn an_unreadable_row_marks_the_trades_around_it_once() {
    let bad = |at: i64| (at, false);
    let good = |at: i64| (at, true);
    let rows = [
        ("no bad row", vec![vec![good(11), good(12)]], vec![]),
        (
            "between two trades",
            vec![vec![good(11), bad(12), bad(13), good(14), good(15)]],
            vec![(11, 14)],
        ),
        (
            "two stretches",
            vec![vec![bad(11), good(12), bad(13), good(14)]],
            vec![(10, 12), (12, 14)],
        ),
        (
            "told with the next trade",
            vec![vec![bad(11)], vec![], vec![good(12)], vec![good(13)]],
            vec![(10, 12)],
        ),
        (
            "sent again by a reconnect",
            vec![vec![bad(11), good(12)], vec![good(10), bad(11), good(13)]],
            vec![(10, 12)],
        ),
        (
            "sent again at the tape's own time",
            vec![vec![bad(10)], vec![good(10)], vec![bad(10)], vec![good(11)]],
            vec![(10, 10)],
        ),
        (
            "older than the tape, as a late trade",
            vec![vec![bad(9)], vec![good(11)]],
            vec![],
        ),
    ];
    for (row, batches, expected) in rows {
        let mut mapper = TradeMapper::new("BTC");
        let first = vec![raw(8, 8, "?"), raw(10, 10, "B")];
        let opening = mapper.map_batch(first);
        assert!(opening.losses.is_empty(), "{row}: no tape yet");
        let mut losses = Vec::new();
        for batch in batches {
            mapper.resume();
            // The held trade opens each batch: no reconnect loses anything.
            let held = std::iter::once(raw(10, 10, "B"));
            let sent = batch.into_iter().map(|(at, readable)| {
                let tid = at as u64 + 100;
                if readable {
                    raw(tid + 100, at, "B")
                } else {
                    raw(tid, at, "?")
                }
            });
            let mapped = mapper.map_batch(held.chain(sent).collect());
            losses.extend((mapped.losses.iter()).map(|gap| (gap.from_ms, gap.to_ms)));
        }
        assert_eq!(losses, expected, "{row}");
    }
}

/// Another coin's row is not a trade this tape lacks.
#[test]
fn another_coins_row_marks_nothing() {
    let mut mapper = TradeMapper::new("BTC");
    mapper.map_batch(vec![raw(1, 1_000, "B")]);
    let mut other = raw(2, 1_001, "B");
    other.coin = "ETH".to_owned();
    let batch = mapper.map_batch(vec![other, raw(3, 1_002, "B")]);
    assert_eq!(batch.errors.len(), 1);
    assert!(batch.losses.is_empty());
}
