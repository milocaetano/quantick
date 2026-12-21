use super::*;
use crate::capture::CaptureConfig;
use quantick_orderbook::{BookCoverage, BookLevel};
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn level(price: &str, quantity: &str) -> BookLevel {
    BookLevel::new(dec(price), dec(quantity)).unwrap()
}

fn snapshot(update_id: u64) -> BookSnapshot {
    BookSnapshot::new(
        update_id,
        vec![level("99", "2"), level("100", "3")],
        vec![level("101", "4"), level("102", "5")],
        BookCoverage::Full,
    )
}

fn enabled_config() -> CaptureConfig {
    CaptureConfig {
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    }
}

fn trade(id: u64, timestamp_ms: i64, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms,
        price: dec("101"),
        quantity: dec("2"),
        side,
    }
}

#[test]
fn coverage_and_runs_begin_only_when_snapshot_syncs() {
    let mut history = LiquidityHistory::new(enabled_config());
    assert_eq!(history.status(), HistoryStatus::Empty);
    assert_eq!(history.runs().count(), 0);
    assert_eq!(history.coverage_segments().count(), 0);

    let delta = BookDelta::new(1, 1, vec![], vec![]);
    assert!(matches!(
        history.apply_delta(90, &delta),
        Err(HistoryError::NotSynchronized)
    ));
    assert_eq!(history.coverage_segments().count(), 0);

    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    assert_eq!(
        history.status(),
        HistoryStatus::Synced {
            generation: 1,
            last_update_id: Some(10),
            last_event_ms: 100,
        }
    );
    assert_eq!(
        history.coverage_segments().collect::<Vec<_>>(),
        [&CoverageSegment {
            generation: 1,
            start_ms: 100,
            end_ms: None,
        }]
    );
    assert_eq!(history.active_level_count(), 4);
    assert!(history.runs().all(|run| run.start_ms == 100));
}

#[test]
fn bucket_total_is_rle_encoded_not_individual_level_churn() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            100,
            1,
            BookSnapshot::new(
                10,
                vec![level("100.1", "2"), level("100.9", "3")],
                vec![level("102", "1")],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    let initial_bid = history
        .runs()
        .find(|run| run.side == BookSide::Bid)
        .unwrap();
    assert_eq!(initial_bid.price_bucket, dec("100"));
    assert_eq!(initial_bid.quantity, dec("5"));

    // Both exchange levels change, but their bucket sum remains five.
    history
        .apply_delta(
            110,
            &BookDelta::new(
                11,
                11,
                vec![level("100.1", "4"), level("100.9", "1")],
                vec![],
            ),
        )
        .unwrap();
    assert_eq!(history.archived_run_count(), 0);
    let unchanged = history
        .runs()
        .find(|run| run.side == BookSide::Bid)
        .unwrap();
    assert_eq!(unchanged.start_ms, 100);
    assert_eq!(unchanged.quantity, dec("5"));

    history
        .apply_delta(
            120,
            &BookDelta::new(12, 12, vec![level("100.9", "2")], vec![]),
        )
        .unwrap();
    let bid_runs: Vec<_> = history
        .runs()
        .filter(|run| run.side == BookSide::Bid)
        .collect();
    assert_eq!(bid_runs.len(), 2);
    assert!(
        bid_runs.iter().any(|run| {
            run.quantity == dec("5") && run.start_ms == 100 && run.end_ms == Some(120)
        })
    );
    assert!(
        bid_runs
            .iter()
            .any(|run| { run.quantity == dec("6") && run.start_ms == 120 && run.end_ms.is_none() })
    );
}

#[test]
fn small_quantity_churn_merges_into_one_band() {
    let mut history = LiquidityHistory::new(enabled_config());
    history
        .install_snapshot(
            100,
            1,
            BookSnapshot::new(
                10,
                vec![level("100", "100")],
                vec![level("101", "50")],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    let before = history.archived_run_count();
    // A +5% wiggle on the bid stays a single band (no new run).
    history
        .apply_delta(
            110,
            &BookDelta::new(11, 11, vec![level("100", "105")], vec![]),
        )
        .unwrap();
    assert_eq!(
        history.archived_run_count(),
        before,
        "small churn must not split"
    );
    // A big move from the open run's value does split.
    history
        .apply_delta(
            120,
            &BookDelta::new(12, 12, vec![level("100", "130")], vec![]),
        )
        .unwrap();
    assert!(
        history.archived_run_count() > before,
        "a real change must split"
    );
}

#[test]
fn indexed_run_query_matches_full_intersection_filter() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    history
        .apply_delta(120, &BookDelta::new(11, 11, vec![level("99", "7")], vec![]))
        .unwrap();
    history
        .apply_delta(
            130,
            &BookDelta::new(12, 12, vec![], vec![level("101", "8")]),
        )
        .unwrap();

    let start_ms = 121;
    let end_ms = 131;
    let latest_ms = history.latest_book_ms().unwrap();
    let expected: Vec<_> = history
        .runs()
        .filter(|run| run.start_ms < end_ms && run.end_ms.unwrap_or(latest_ms) > start_ms)
        .cloned()
        .collect();
    let indexed: Vec<_> = history
        .runs_intersecting(start_ms, end_ms)
        .cloned()
        .collect();
    assert_eq!(indexed, expected);
}

#[test]
fn resync_closes_generation_and_preserves_explicit_gap() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    history.mark_gap(150, "sequence_gap").unwrap();

    assert!(matches!(
        history.status(),
        HistoryStatus::Gap {
            from_generation: Some(1),
            start_ms: 150,
            ..
        }
    ));
    assert_eq!(history.active_level_count(), 0);
    assert!(!history.book().is_initialized());

    history.install_snapshot(200, 2, snapshot(50)).unwrap();
    let segments: Vec<_> = history.coverage_segments().cloned().collect();
    assert_eq!(
        segments,
        [
            CoverageSegment {
                generation: 1,
                start_ms: 100,
                end_ms: Some(150),
            },
            CoverageSegment {
                generation: 2,
                start_ms: 200,
                end_ms: None,
            },
        ]
    );
    let gaps: Vec<_> = history.coverage_gaps().cloned().collect();
    assert_eq!(
        gaps,
        [CoverageGap {
            from_generation: Some(1),
            to_generation: Some(2),
            start_ms: 150,
            end_ms: Some(200),
            reason: "sequence_gap".to_owned(),
        }]
    );
    assert!(
        history
            .runs()
            .filter(|run| run.generation == 1)
            .all(|run| run.end_ms == Some(150))
    );
    assert!(
        history
            .runs()
            .filter(|run| run.generation == 2)
            .all(|run| run.start_ms == 200)
    );
}

#[test]
fn rejected_delta_opens_gap_and_requires_new_snapshot() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    let error = history
        .apply_delta(
            120,
            &BookDelta::new(12, 12, vec![level("100", "9")], vec![]),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        HistoryError::Book(BookError::SequenceGap { .. })
    ));
    assert!(matches!(history.status(), HistoryStatus::Gap { .. }));
    assert!(matches!(
        history.apply_delta(130, &BookDelta::new(13, 13, vec![], vec![])),
        Err(HistoryError::NotSynchronized)
    ));
}

#[test]
fn retention_clips_runs_and_coverage_to_the_honest_window() {
    let config = CaptureConfig {
        retention_ms: 1_000,
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    history.install_snapshot(0, 1, snapshot(10)).unwrap();
    history
        .apply_delta(
            500,
            &BookDelta::new(11, 11, vec![level("100", "7")], vec![]),
        )
        .unwrap();
    history
        .apply_delta(
            1_500,
            &BookDelta::new(12, 12, vec![level("100", "8")], vec![]),
        )
        .unwrap();

    assert!(history.runs().all(|run| run.start_ms >= 500));
    assert_eq!(history.coverage_segments().next().unwrap().start_ms, 500);
    assert!(history.counters().runs_evicted > 0);
}

/// Retention names the latest cutoff it truncated the book at, and a
/// grouping reset, dropping the book, forgets it.
#[test]
fn a_truncation_names_its_cutoff_until_a_reset() {
    let config = CaptureConfig {
        retention_ms: 1_000,
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    assert_eq!(history.truncated_through_ms(), None, "nothing recorded");
    history.install_snapshot(0, 1, snapshot(10)).unwrap();
    for (id, timestamp_ms, cutoff_ms) in [(11, 1_500, 500), (12, 1_700, 700)] {
        history
            .apply_delta(
                timestamp_ms,
                &BookDelta::new(id, id, vec![level("100", "7")], vec![]),
            )
            .unwrap();
        assert_eq!(
            history.truncated_through_ms(),
            Some(cutoff_ms),
            "after the book at {timestamp_ms}"
        );
    }
    history.reset_price_grouping(dec("2")).unwrap();
    assert_eq!(
        history.truncated_through_ms(),
        None,
        "after a grouping reset"
    );
}

#[test]
fn run_and_aggression_caps_evict_oldest_records() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        max_history_runs: 1,
        max_aggressions: 2,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    for (id, timestamp, quantity) in [(11, 110, "6"), (12, 120, "7"), (13, 130, "8")] {
        history
            .apply_delta(
                timestamp,
                &BookDelta::new(id, id, vec![level("100", quantity)], vec![]),
            )
            .unwrap();
    }
    assert!(history.archived_run_count() <= 1);
    assert!(history.counters().runs_evicted > 0);

    history.record_aggression(&trade(1, 131, Side::Buy));
    history.record_aggression(&trade(2, 132, Side::Sell));
    history.record_aggression(&trade(3, 133, Side::Buy));
    assert_eq!(
        history
            .aggressions()
            .map(|aggression| aggression.agg_id)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(history.counters().aggressions_evicted, 1);
}

/// Retention bounds what the chart draws, never what a quantity means:
/// evicting the session's biggest print must not move the size scale, or
/// every bubble would quietly inflate as the big prints age out.
#[test]
fn evicting_a_print_never_moves_the_bubble_scale() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        max_aggressions: 1,
        bubble_cluster_ms: 0,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    history.record_aggression(&Trade {
        agg_id: 1,
        timestamp_ms: 100,
        price: dec("101"),
        quantity: dec("50"),
        side: Side::Buy,
    });
    let anchored = history.bubble_size_reference();
    assert_eq!(anchored, dec("50"));

    // The cap evicts the big print; the scale still remembers it.
    history.record_aggression(&trade(2, 200, Side::Sell));
    assert_eq!(history.aggressions().count(), 1);
    assert_eq!(history.counters().aggressions_evicted, 1);
    assert_eq!(history.bubble_size_reference(), anchored);
}

/// The count cap leaves the protected prints and still evicts older ones;
/// the byte cap bounds even protected ones.
#[test]
fn the_count_cap_leaves_protected_prints() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        max_aggressions: 2,
        bubble_cluster_ms: 0,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config.clone());
    history.protect_prints_from(Some(200));
    for (agg_id, timestamp_ms) in [(1, 100), (2, 150), (3, 200), (4, 250), (5, 300)] {
        history.record_aggression(&trade(agg_id, timestamp_ms, Side::Buy));
    }
    let kept: Vec<i64> = history
        .aggressions()
        .map(|print| print.timestamp_ms)
        .collect();
    assert_eq!(
        kept,
        [200, 250, 300],
        "the cap stops at the protected print"
    );
    assert_eq!(history.evicted_through_ms(), Some(150));

    let mut bounded = LiquidityHistory::new(CaptureConfig {
        max_history_bytes: 1_024,
        ..config
    });
    bounded.protect_prints_from(Some(0));
    for agg_id in 1..=200 {
        bounded.record_aggression(&trade(agg_id, i64::try_from(agg_id).unwrap(), Side::Buy));
    }
    assert!(
        bounded.approximate_history_bytes() <= 1_024,
        "the byte cap still holds"
    );
}

/// Changing the clustering window changes what "one cluster" means, so
/// the scale rebuilds from the retained prints — and a structural
/// grouping reset starts it over with the history it just cleared.
#[test]
fn cluster_window_changes_rebuild_the_bubble_scale_from_retained_prints() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        bubble_cluster_ms: 0,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config.clone());
    // Two raw prints on one level, 500ms apart: separate clusters raw,
    // one cluster of 4 once the window covers them.
    history.record_aggression(&trade(1, 100, Side::Buy));
    history.record_aggression(&trade(2, 600, Side::Buy));
    assert_eq!(history.bubble_size_reference(), dec("2"));

    history
        .update_config(CaptureConfig {
            bubble_cluster_ms: 1_000,
            ..config
        })
        .unwrap();
    assert_eq!(history.bubble_size_reference(), dec("4"));

    // A grouping reset drops the prints, and the scale with them.
    history.reset_price_grouping(dec("2")).unwrap();
    assert_eq!(history.bubble_size_reference(), Decimal::ZERO);
}

#[test]
fn approximate_byte_budget_truncates_oldest_complete_history() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        max_history_bytes: 1_024,
        max_history_runs: 10_000,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    history.install_snapshot(100, 1, snapshot(10)).unwrap();

    for step in 1_u64..=20 {
        let quantity = Decimal::from(step + 10);
        history
            .apply_delta(
                100 + step as i64,
                &BookDelta::new(
                    10 + step,
                    10 + step,
                    vec![
                        BookLevel::new(dec("99"), quantity).unwrap(),
                        BookLevel::new(dec("100"), quantity).unwrap(),
                    ],
                    vec![
                        BookLevel::new(dec("101"), quantity).unwrap(),
                        BookLevel::new(dec("102"), quantity).unwrap(),
                    ],
                ),
            )
            .unwrap();
    }

    assert!(history.approximate_history_bytes() <= 1_024);
    assert!(history.counters().runs_evicted > 0);
    let coverage_start = history.coverage_segments().next().unwrap().start_ms;
    assert!(
        history.runs().all(|run| run.start_ms >= coverage_start),
        "coverage may not claim history older than retained runs"
    );
}

#[test]
fn aggression_mapping_never_mutates_the_order_book() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    let before = history.book().clone();

    history.record_aggression(&trade(1, 101, Side::Buy));
    history.record_aggression(&trade(2, 102, Side::Sell));

    assert_eq!(history.book(), &before);
    let aggressions: Vec<_> = history.aggressions().collect();
    assert_eq!(aggressions[0].side, Side::Buy);
    assert_eq!(aggressions[1].side, Side::Sell);
}

#[test]
fn grouping_change_requires_explicit_reset() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();

    let requested = CaptureConfig {
        price_grouping: dec("0.5"),
        ..history.config().clone()
    };
    assert!(matches!(
        history.update_config(requested),
        Err(HistoryError::PriceGroupingResetRequired {
            current,
            requested
        }) if current == Decimal::ONE && requested == dec("0.5")
    ));
    assert!(history.book().is_initialized());

    let reset = history.reset_price_grouping(dec("0.5")).unwrap();
    assert_eq!(reset.previous, Decimal::ONE);
    assert_eq!(reset.current, dec("0.5"));
    assert!(reset.dropped_runs > 0);
    assert_eq!(history.status(), HistoryStatus::Empty);
    assert_eq!(history.runs().count(), 0);
    assert!(!history.book().is_initialized());
}

#[test]
fn stale_delta_does_not_split_runs() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    let runs_before = history.runs().count();
    let outcome = history
        .apply_delta(
            110,
            &BookDelta::new(9, 10, vec![level("100", "999")], vec![]),
        )
        .unwrap();
    assert!(matches!(outcome, ApplyOutcome::Stale { .. }));
    assert_eq!(history.runs().count(), runs_before);
    assert_eq!(history.counters().deltas_stale, 1);
}

#[test]
fn rejects_backwards_book_time_and_reused_generation() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.install_snapshot(100, 1, snapshot(10)).unwrap();
    assert!(matches!(
        history.mark_gap(99, "late"),
        Err(HistoryError::BackwardsTimestamp {
            last_ms: 100,
            got_ms: 99
        })
    ));
    history.mark_gap(110, "resync").unwrap();
    assert!(matches!(
        history.install_snapshot(120, 1, snapshot(20)),
        Err(HistoryError::GenerationNotAdvanced {
            previous: 1,
            got: 1
        })
    ));
}
/// The distance between the two clocks is exactly the gap the trader sees
/// between the newest bubble and the tape's right edge.
///
/// It is worth a number of its own because the chart cannot show it any
/// other way: the depth map is drawn out to the book's clock and the
/// bubbles to the print clock, so the two halves of one frame end in
/// different places and nothing on the canvas says by how much. Past the
/// lane's own window the bubbles stop being drawn on the tape altogether,
/// which reads as "no aggression happened" — the one thing it never means.
#[test]
fn the_gap_between_the_two_clocks_is_reported_as_a_number() {
    let config = CaptureConfig {
        price_grouping: Decimal::ONE,
        ..CaptureConfig::default()
    };
    let mut history = LiquidityHistory::new(config);
    assert_eq!(
        history.tape_age(),
        None,
        "no clock has moved: there is nothing to report"
    );

    history.install_snapshot(10_000, 1, snapshot(10)).unwrap();
    assert_eq!(
        history.tape_age(),
        None,
        "one book instant is the zero, not yet an observation window"
    );
    // The book carries on with nothing printing: the tape has no mark to
    // be late, and the only honest measure is how long it has watched.
    // Every restart and every symbol switch enters this state, so a chart
    // opened into a lull would otherwise sit empty and say nothing.
    history
        .apply_delta(
            14_000,
            &BookDelta::new(11, 11, vec![level("100", "7")], vec![]),
        )
        .unwrap();
    assert_eq!(history.tape_age(), Some(TapeAge::NothingYet(4_000)));

    // A print from four seconds before the book's instant: the bubble is
    // drawn four seconds left of an edge the book put where it is.
    history.record_aggression(&Trade {
        agg_id: 1,
        timestamp_ms: 6_000,
        price: Decimal::from(100),
        quantity: Decimal::from(2),
        side: Side::Buy,
    });
    assert_eq!(history.tape_age(), Some(TapeAge::Behind(8_000)));

    // The tape catches up: the two clocks agree and there is nothing to
    // declare. Reported as absent rather than as zero, so a caller cannot
    // print "0 s behind" at a tape that is perfectly current.
    history.record_aggression(&Trade {
        agg_id: 2,
        timestamp_ms: 14_000,
        price: Decimal::from(100),
        quantity: Decimal::from(2),
        side: Side::Buy,
    });
    assert_eq!(history.tape_age(), None);

    // And a tape running ahead of the book is not a late tape either —
    // the lane's edge follows whichever clock is newer, so the newest
    // bubble is sitting on it.
    history.record_aggression(&Trade {
        agg_id: 3,
        timestamp_ms: 16_000,
        price: Decimal::from(100),
        quantity: Decimal::from(2),
        side: Side::Buy,
    });
    assert_eq!(history.tape_age(), None);
}

/// The live projection cuts the tape at the live seam every frame. Prints
/// arrive in time order on every venue this app reads, so the cut starts
/// at the seam instead of walking every retained print — the walk that
/// grew with the session until the 100,000-print cap bound it.
#[test]
fn a_cut_in_time_order_starts_at_the_seam() {
    let mut history = LiquidityHistory::new(enabled_config());
    for id in 1..=10 {
        history.record_aggression(&trade(id, id as i64 * 10, Side::Buy));
    }
    let cut: Vec<u64> = history.aggressions_since(55).map(|a| a.agg_id).collect();
    assert_eq!(cut, vec![6, 7, 8, 9, 10]);
    assert_eq!(history.aggressions_since(i64::MIN).count(), 10);
    assert_eq!(history.aggressions_since(1_000).count(), 0);
    assert_eq!(history.aggression_count(), 10);
}

/// The retained tape is only *almost* in time order: a print can arrive
/// older than the one before it. Such a print must never hide one the cut
/// owns, and must not turn the seam cut off for as long as it is retained
/// — up to a whole retention window.
#[test]
fn a_late_print_neither_hides_a_print_from_the_cut_nor_turns_it_off() {
    let mut history = LiquidityHistory::new(CaptureConfig {
        max_aggressions: 6,
        ..enabled_config()
    });
    let owned = |history: &LiquidityHistory, from: i64| -> Vec<u64> {
        let mut ids: Vec<u64> = history
            .aggressions_since(from)
            .filter(|a| a.timestamp_ms >= from)
            .map(|a| a.agg_id)
            .collect();
        ids.sort_unstable();
        ids
    };
    let every = |history: &LiquidityHistory, from: i64| -> Vec<u64> {
        let mut ids: Vec<u64> = history
            .aggressions()
            .filter(|a| a.timestamp_ms >= from)
            .map(|a| a.agg_id)
            .collect();
        ids.sort_unstable();
        ids
    };
    for (id, at) in [(1, 10), (2, 30), (3, 20), (4, 40), (5, 50), (6, 60)] {
        history.record_aggression(&trade(id, at, Side::Sell));
    }
    for from in [0, 15, 20, 25, 30, 35, 55, 61] {
        assert_eq!(
            owned(&history, from),
            every(&history, from),
            "cut at {from}"
        );
    }
    assert_eq!(
        history.aggressions_since(55).count(),
        1,
        "the late print (3 at 20) does not make a cut at 55 walk the tape"
    );

    // A late print at the newest end, then the cap evicts from the front.
    history.record_aggression(&trade(7, 15, Side::Buy));
    for from in [0, 15, 16, 55, 61] {
        assert_eq!(
            owned(&history, from),
            every(&history, from),
            "cut at {from}"
        );
    }
    assert!(history.aggressions_since(55).count() <= 2);
}

/// Levels a side the fixture's ladder shows, one tick apart: MetaTrader's
/// DOM, differed into a snapshot and deltas as the bridge's is.
const LADDER: i64 = 10;

fn ladder(best_bid: i64) -> (Vec<BookLevel>, Vec<BookLevel>) {
    let rung = |price: i64| level(&price.to_string(), "7");
    (
        (0..LADDER).map(|k| rung(best_bid - k)).collect(),
        (0..LADDER).map(|k| rung(best_bid + 1 + k)).collect(),
    )
}

/// Feed `images` through the differ a full-image venue is read with.
fn observe_images(
    coverage: BookCoverage,
    images: &[(i64, Vec<BookLevel>, Vec<BookLevel>)],
) -> LiquidityHistory {
    use quantick_orderbook::{ImageOutcome, SnapshotDiffer};
    let mut differ = SnapshotDiffer::new(coverage);
    let mut history = LiquidityHistory::new(enabled_config());
    for (at_ms, bids, asks) in images {
        match differ.observe(bids, asks) {
            ImageOutcome::Snapshot(snapshot) => {
                history.install_snapshot(*at_ms, 1, snapshot).unwrap();
            }
            ImageOutcome::Delta(delta) => {
                history.apply_delta(*at_ms, &delta).unwrap();
            }
            ImageOutcome::Unchanged => {}
            ImageOutcome::Crossed { .. } => panic!("the fixture never crosses"),
        }
    }
    history
}

/// The reductions a native-row projection would turn into marks.
fn drawn_reductions(history: &LiquidityHistory) -> Vec<(BookSide, Decimal, bool)> {
    use crate::capture::DisplayGrouping;
    use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, dec("100"));
    let grouped = sweep_grouped_runs(
        history.runs(),
        history.coverage_segments(),
        grouping,
        GroupingWindow {
            start_ms: 0,
            end_ms: 10_000,
            open_run_end_ms: history.latest_book_ms().unwrap(),
            price_low: dec("0"),
            price_high: dec("1000"),
        },
    );
    crate::interaction::liquidity_events(&grouped.transitions)
        .into_iter()
        .map(|event| (event.side, event.price_bucket, event.full_removal))
        .collect()
}

fn window() -> BookCoverage {
    BookCoverage::Window {
        levels_per_side: LADDER as usize,
    }
}

#[test]
fn a_level_sliding_off_a_depth_window_is_not_a_reduction() {
    // The price climbs three ticks. Each step the ladder gains a bid at
    // the top and stops showing its lowest one; the asks lose their best
    // (lifted) and show one more at the far end.
    let images: Vec<_> = (0..4)
        .map(|step| {
            let (bids, asks) = ladder(500 + step);
            (100 + step * 100, bids, asks)
        })
        .collect();
    let history = observe_images(window(), &images);

    let left: Vec<_> = history
        .runs()
        .filter(|run| run.left_view)
        .map(|run| (run.side, run.price_bucket, run.end_ms))
        .collect();
    assert_eq!(
        left,
        [
            (BookSide::Bid, dec("491"), Some(200)),
            (BookSide::Bid, dec("492"), Some(300)),
            (BookSide::Bid, dec("493"), Some(400)),
        ],
        "the three bids that slid off the far end, and nothing else"
    );
    assert_eq!(
        drawn_reductions(&history),
        [
            (BookSide::Ask, dec("501"), true),
            (BookSide::Ask, dec("502"), true),
            (BookSide::Ask, dec("503"), true),
        ],
        "only the asks the price went through are reductions"
    );
    let mut exact = Vec::new();
    let end = crate::flow_read::FlowRead::reductions(
        &history,
        crate::flow_read::FlowWindow {
            from_ms: 0,
            until_ms: 10_000,
            max_items: 64,
            skip: 0,
        },
        1,
        &mut |event: &crate::interaction::LiquidityEvent| {
            exact.push((event.side, event.price_bucket, event.before, event.after));
            std::ops::ControlFlow::Continue(())
        },
    );
    assert!(
        !matches!(end, crate::flow_read::FlowReadEnd::Truncated { .. }),
        "{end:?}"
    );
    assert_eq!(
        exact,
        [
            (BookSide::Ask, dec("501"), dec("7"), dec("0")),
            (BookSide::Ask, dec("502"), dec("7"), dec("0")),
            (BookSide::Ask, dec("503"), dec("7"), dec("0")),
        ],
        "the exact log reads the same: a bid leaving the view is no fall"
    );
}

#[test]
fn a_jump_takes_every_level_it_leaves_behind_out_of_view() {
    let (bids, asks) = ladder(500);
    let (jumped_bids, jumped_asks) = ladder(506);
    let history = observe_images(
        window(),
        &[(100, bids, asks), (200, jumped_bids, jumped_asks)],
    );
    let left = history.runs().filter(|run| run.left_view).count();
    assert_eq!(left, 6, "bids 491..=496 left the ten-level view");
    let reductions = drawn_reductions(&history);
    assert!(
        reductions.iter().all(|(side, _, _)| *side == BookSide::Ask),
        "no bid was reported gone: {reductions:?}"
    );
}

#[test]
fn a_pull_at_the_far_edge_of_a_depth_window_stays_a_reduction() {
    // The outermost bid is cancelled. The ladder then shows the next
    // level out, so the far edge moves away from the price, not towards.
    let (bids, asks) = ladder(500);
    let mut pulled = bids.clone();
    pulled.pop();
    pulled.push(level("490", "7"));
    let history = observe_images(window(), &[(100, bids, asks.clone()), (200, pulled, asks)]);
    assert!(history.runs().all(|run| !run.left_view));
    assert_eq!(
        drawn_reductions(&history),
        [(BookSide::Bid, dec("491"), true)]
    );
}

#[test]
fn a_pull_from_a_ladder_with_room_stays_a_reduction() {
    // Nine bids remain: the view was not what removed the tenth.
    let (bids, asks) = ladder(500);
    let mut thinner = bids.clone();
    thinner.pop();
    let history = observe_images(window(), &[(100, bids, asks.clone()), (200, thinner, asks)]);
    assert!(history.runs().all(|run| !run.left_view));
    assert_eq!(
        drawn_reductions(&history),
        [(BookSide::Bid, dec("491"), true)]
    );
}

#[test]
fn a_diff_stream_reports_its_far_edge_removals() {
    // Binance's book is a starting image plus the exchange's own updates:
    // a level it zeroes was reported gone, wherever it sits.
    let images: Vec<_> = (0..2)
        .map(|step| {
            let (bids, asks) = ladder(500 + step);
            (100 + step * 100, bids, asks)
        })
        .collect();
    let history = observe_images(
        BookCoverage::Limited {
            levels_per_side: LADDER as usize,
        },
        &images,
    );
    assert!(history.runs().all(|run| !run.left_view));
    assert_eq!(
        drawn_reductions(&history),
        [
            (BookSide::Bid, dec("491"), true),
            (BookSide::Ask, dec("501"), true),
        ]
    );
}

/// Each row applies one event to a synchronized history under a one-second
/// retention: only an event that replaces what the history held advances
/// its epoch; an extension, a print or a retention cut never does.
#[test]
fn only_a_replacing_event_advances_the_epoch() {
    type Event = fn(&mut LiquidityHistory);
    let rows: [(&str, Event, bool); 7] = [
        (
            "delta",
            |history| {
                let delta = BookDelta::new(11, 11, vec![level("99", "7")], vec![]);
                history.apply_delta(200, &delta).unwrap();
            },
            false,
        ),
        (
            "print",
            |history| history.record_aggression(&trade(1, 200, Side::Buy)),
            false,
        ),
        (
            "retention cut",
            |history| {
                let delta = BookDelta::new(11, 11, vec![level("99", "7")], vec![]);
                history.apply_delta(5_000, &delta).unwrap();
            },
            false,
        ),
        (
            "snapshot",
            |history| history.install_snapshot(200, 2, snapshot(20)).unwrap(),
            true,
        ),
        (
            "gap",
            |history| history.mark_gap(200, "test").unwrap(),
            true,
        ),
        (
            "grouping reset",
            |history| {
                history.reset_price_grouping(Decimal::TWO).unwrap();
            },
            true,
        ),
        (
            "grouping resize",
            |history| {
                history.resize_capture_grouping(Decimal::TWO).unwrap();
            },
            true,
        ),
    ];
    for (name, event, advances) in rows {
        let mut history = LiquidityHistory::new(CaptureConfig {
            retention_ms: 1_000,
            ..enabled_config()
        });
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        let before = history.epoch();
        event(&mut history);
        assert_eq!(history.epoch() != before, advances, "{name}");
    }
}

/// A history that replaces another starts past its epoch, so no cache built
/// on the old one matches the new, even after as many events.
#[test]
fn a_succeeding_history_never_reuses_its_predecessors_epoch() {
    let mut old = LiquidityHistory::new(enabled_config());
    old.install_snapshot(100, 1, snapshot(10)).unwrap();
    let mut new = LiquidityHistory::new(enabled_config()).succeeding(old.epoch());
    new.install_snapshot(100, 1, snapshot(10)).unwrap();
    assert!(new.epoch() > old.epoch());
}
