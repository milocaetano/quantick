use super::*;

const FEED: &str = "binance";
const SYMBOL: &str = "BTCUSDT";

/// One print per timestamp, ordered as every feed's batches are.
fn batch(stamps: &[i64]) -> Vec<Trade> {
    stamps
        .iter()
        .map(|&timestamp_ms| Trade {
            timestamp_ms,
            price: rust_decimal::Decimal::ONE,
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
            agg_id: 0,
        })
        .collect()
}

fn stamps(trades: &[Trade]) -> Vec<i64> {
    trades.iter().map(|trade| trade.timestamp_ms).collect()
}

fn armed_at(floor_ms: i64) -> TimelineSeams {
    let mut seams = TimelineSeams::default();
    seams.arm(Some(floor_ms));
    seams
}

#[test]
fn a_resumed_batch_drops_the_overlap_at_and_before_the_floor() {
    for (row, replayed, kept) in [
        ("whole window replayed", vec![10, 20, 30], vec![]),
        ("print on the floor's own ms", vec![20, 30, 40], vec![40]),
        ("same-ms prints at the floor", vec![30, 30, 31], vec![31]),
        ("nothing replayed", vec![31, 40], vec![31, 40]),
    ] {
        let replayed = batch(&replayed);
        let mut seams = armed_at(30);
        assert_eq!(stamps(seams.resume(&replayed, FEED, SYMBOL)), kept, "{row}");
    }
}

#[test]
fn the_floor_lives_for_exactly_one_event_with_prints() {
    for (row, first_event) in [
        ("only overlap", batch(&[5, 10])),
        ("fresh prints", batch(&[10, 11])),
    ] {
        let mut seams = armed_at(10);
        seams.resume(&first_event, FEED, SYMBOL);
        assert!(!seams.armed(), "{row}: the first event takes the floor");
        let older = batch(&[1, 2]);
        assert!(
            seams.resume(&older, FEED, SYMBOL).is_empty(),
            "{row}: an unarmed timeline resumes nothing, so the next page takes the ordinary path"
        );
    }
}

#[test]
fn an_empty_answer_leaves_the_hole_to_the_first_print() {
    let floor = 1_000;
    let late = floor + MIN_MARKED_GAP_MS;
    for (row, first_print, gap) in [
        ("time missing", late, Some((floor, late))),
        ("no time missing", floor + 1, None),
    ] {
        let mut seams = armed_at(floor);
        assert!(seams.resume(&[], FEED, SYMBOL).is_empty(), "{row}");
        let live = batch(&[first_print]);
        let fresh = seams.resume(&live, FEED, SYMBOL);
        assert_eq!(stamps(fresh), [first_print], "{row}");
        let gaps = seams.gaps().iter().map(|gap| (gap.from_ms, gap.to_ms));
        assert_eq!(gaps.collect::<Vec<_>>(), Vec::from_iter(gap), "{row}");
        assert!(!seams.armed(), "{row}");
    }
}

#[test]
fn the_silence_before_the_first_fresh_print_is_marked_from_the_threshold() {
    let floor = 1_000;
    for (row, first_fresh, marked) in [
        ("at the threshold", floor + MIN_MARKED_GAP_MS, true),
        ("one ms under", floor + MIN_MARKED_GAP_MS - 1, false),
        ("four minutes", floor + 4 * 60_000, true),
    ] {
        let mut seams = armed_at(floor);
        seams.resume(&batch(&[floor, first_fresh]), FEED, SYMBOL);
        let expected: &[FeedGap] = if marked {
            &[FeedGap {
                from_ms: floor,
                to_ms: first_fresh,
            }]
        } else {
            &[]
        };
        assert_eq!(seams.gaps(), expected, "{row}");
        assert_eq!(seams.outages().len(), expected.len(), "{row}");
    }
}

#[test]
fn retained_gaps_skip_the_threshold_and_evict_the_oldest() {
    let mut seams = TimelineSeams::default();
    let equal = FeedGap {
        from_ms: 7,
        to_ms: 7,
    };
    seams.retain(equal, FEED, SYMBOL);
    assert_eq!(
        seams.gaps(),
        &[equal],
        "equal bounds can still bracket missing source messages"
    );

    for n in 1..=MAX_REMEMBERED_GAPS as i64 {
        seams.retain(
            FeedGap {
                from_ms: n * 100,
                to_ms: n * 100 + 1,
            },
            FEED,
            SYMBOL,
        );
    }
    assert_eq!(seams.gaps().len(), MAX_REMEMBERED_GAPS, "bounded");
    assert_eq!(
        seams.gaps().first().map(|gap| gap.from_ms),
        Some(100),
        "the oldest gap fell off"
    );
}

#[test]
fn a_demo_gap_waits_for_two_bars_and_lands_once_at_the_middle_open() {
    let silence = MIN_MARKED_GAP_MS * 2;
    let mut seams = TimelineSeams::with_demo(Some(silence));
    let open_at = |index: usize| 60_000 * (index as i64 + 1);

    seams.land_demo(1, open_at, FEED, SYMBOL);
    assert!(seams.gaps().is_empty(), "one bar has no seam to sit on");

    seams.land_demo(4, open_at, FEED, SYMBOL);
    seams.land_demo(4, open_at, FEED, SYMBOL);
    assert_eq!(
        seams.gaps(),
        &[FeedGap {
            from_ms: open_at(2) - silence,
            to_ms: open_at(2),
        }],
        "one gap, ending at the middle bar's open"
    );
}

#[test]
fn forgetting_the_timeline_clears_floor_and_gaps_but_keeps_the_demo() {
    let mut seams = TimelineSeams::with_demo(Some(MIN_MARKED_GAP_MS));
    seams.arm(Some(10));
    seams.retain(
        FeedGap {
            from_ms: 1,
            to_ms: 2,
        },
        FEED,
        SYMBOL,
    );

    seams.forget();
    assert_eq!(seams.floor(), None);
    assert!(seams.gaps().is_empty());
    seams.land_demo(2, |_| 100_000, FEED, SYMBOL);
    assert_eq!(
        seams.gaps().len(),
        1,
        "the demo request outlives the timeline"
    );
}

/// Past the bounded list, the oldest gap falls off and the list says from
/// where it is whole again; forgetting the timeline clears that too.
#[test]
fn dropping_the_oldest_gap_says_where_the_list_is_whole_from() {
    let mut seams = TimelineSeams::default();
    for at in 0..MAX_REMEMBERED_GAPS as i64 {
        seams.retain(
            FeedGap {
                from_ms: at * 10,
                to_ms: at * 10 + 5,
            },
            "f",
            "s",
        );
    }
    assert_eq!(seams.whole_from_ms(), None, "every gap kept");
    seams.retain(
        FeedGap {
            from_ms: 1_000,
            to_ms: 1_005,
        },
        "f",
        "s",
    );
    assert_eq!(seams.whole_from_ms(), Some(5));
    seams.forget();
    assert_eq!(seams.whole_from_ms(), None);
}
