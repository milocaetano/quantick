//! The first visible tape frame must not depend on worker scheduling.
use super::super::*;
use super::pane_on;
use quantick_backpressure::progress::{
    Phase, WorkerProgress,
    test_support::{Gate, Hold},
};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_engine::Side;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::frame_stages::{FrameLaps, FrameStage, StageMarks};
use quantick_orderflow::interaction::AggressionCluster;
use quantick_orderflow::projection::{PaneGeometry, PastTape};
use quantick_orderflow::tape_view::TapeEnd;
use std::sync::Arc;

fn held_view(tape_only: bool) -> (OrderflowPane<TestThreads>, Arc<Gate>, Hold) {
    let gate = Gate::new();
    let hold = gate.hold(Phase::Applying);
    let (worker, run) =
        BookWorker::prepared_for_test("WINV26", WorkerProgress::with_clock(gate.clone()));
    let mut view = pane_on("WINV26");
    view.worker = worker;
    let before = view.config.clone();
    view.config = HeatmapConfig::default();
    view.config.live_lane.enabled = true;
    view.config.live_lane.show_aggressions = true;
    view.config.live_lane.tape_only = tape_only;
    view.config.volume_dots.enabled = true;
    view.commit_config_changes(before);
    view.set_live_lane_window(LaneWindow::Fixed { ms: 15_000 });
    std::thread::spawn(run);
    hold.reached();
    (view, gate, hold)
}

fn print(agg_id: u64, timestamp_ms: i64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

fn frame(view: &mut OrderflowPane<TestThreads>, prints: &[Trade]) -> Option<Arc<VisibleOrderflow>> {
    marked_frame(view, prints, &mut ())
}

fn marked_frame(
    view: &mut OrderflowPane<TestThreads>,
    prints: &[Trade],
    marks: &mut dyn StageMarks,
) -> Option<Arc<VisibleOrderflow>> {
    let mut partial = Bar::opened_by(&prints[0]);
    for trade in &prints[1..] {
        partial.extend(trade);
    }
    let now = prints.iter().map(|trade| trade.timestamp_ms).max().unwrap();
    view.set_replay_clock_at(now, Some(now), None);
    view.project_visible(
        VisibleBarTimeline::new(prints.len() as u64, 0, &[], Some(&partial)),
        true,
        true,
        Some(15_000),
        (90.0, 210.0),
        Some(PaneGeometry {
            px_per_bar: 10.0,
            lane_width_px: 640.0,
            lane_window_ms: 15_000,
            height_px: 400.0,
            lane_bars: vec![(partial.open_time, partial.close_time)],
        }),
        marks,
    )
}

/// The tape's live cells as the painter draws them, compared on their facts
/// and never their placement. A sealed published frame leaves its live marks
/// to its cells (`tape_facts`): the painter draws those over its floor in a
/// dot window past its eviction horizon. A frame with pending prints builds
/// them.
fn tape(frame: &VisibleOrderflow) -> Vec<AggressionCluster> {
    let projection = frame.tape_projection();
    let dot_ms = frame
        .volume_dots
        .as_ref()
        .map_or(1, |dots| dots.tape_window_ms.max(1));
    let mut cells: Vec<AggressionCluster> = match (
        projection.unbuilt_live_marks,
        projection.tape_facts.as_deref(),
    ) {
        (Some(_), Some(facts)) => facts
            .clusters
            .iter()
            .filter(|cell| {
                let window = cell.first_timestamp_ms.div_euclid(dot_ms) * dot_ms;
                cell.quantity > Decimal::ZERO
                    && facts.floor.shows(cell.quantity)
                    && facts
                        .evicted_through_ms
                        .is_none_or(|horizon| window > horizon)
            })
            .map(|cell| AggressionCluster {
                timestamp_ms: 0,
                ..cell.clone()
            })
            .collect(),
        _ => projection
            .aggressions
            .iter()
            .filter(|mark| mark.live)
            .map(cell_of)
            .collect(),
    };
    cells.sort_by_key(|cell| (cell.first_timestamp_ms, cell.agg_id));
    cells
}

/// A built mark's facts, its placement dropped.
fn cell_of(mark: &quantick_orderflow::AggressionPrimitive) -> AggressionCluster {
    AggressionCluster {
        agg_id: mark.agg_id,
        agg_ids: mark.agg_ids.clone(),
        generation: mark.generation,
        side: mark.side,
        consumed_side: mark.consumed_side,
        price_bucket: mark.price_bucket,
        price_span: mark.price_span,
        quantity: mark.quantity,
        buy_quantity: mark.buy_quantity,
        price: mark.price,
        timestamp_ms: 0,
        timestamp_quantity: mark.timestamp_quantity,
        first_timestamp_ms: mark.first_timestamp_ms,
        last_timestamp_ms: mark.last_timestamp_ms,
        trade_count: mark.trade_count,
        matched_quantity: mark.matched_quantity,
        liquidity_event_ids: mark.liquidity_event_ids.clone(),
    }
}

#[test]
fn recorded_opening_metadata_survives_mode_changes_but_resets_with_the_source() {
    let (mut view, _, held) = held_view(false);
    view.record_trade(&print(1, 1_017, 100, 74_365, Side::Buy));
    let ordinary_mode = view.recorded_opening_bursts();
    let before = view.config.clone();
    view.config.live_lane.tape_only = true;
    view.commit_config_changes(before);
    view.record_trade(&print(1, 2_017, 110, 25, Side::Sell));
    let enabled_later = view.recorded_opening_bursts();
    view.edit_config(|config| config.volume_dots.ignore_opening_burst_in_scale = true);
    view.stage_capture_grouping_for_test(Decimal::from(5));
    let regrouped = view.recorded_opening_bursts();
    let shown = frame(&mut view, &[print(1, 2_017, 110, 25, Side::Sell)]).unwrap();
    let same_frame = shown
        .tape_projection()
        .tape_facts
        .as_ref()
        .unwrap()
        .opening_bursts
        .clone();
    view.reset_for_symbol("WINV26");
    let reset = view.recorded_opening_bursts();
    view.record_trade(&print(1, 4_017, 120, 2, Side::Buy));
    let restarted = view.recorded_opening_bursts();
    held.release();
    assert_eq!(ordinary_mode, [1_000]);
    assert_eq!(
        enabled_later,
        [1_000],
        "the first visible print after enabling tape is not the recorded opening"
    );
    assert_eq!(regrouped, [1_000]);
    assert_eq!(
        same_frame,
        [1_000],
        "pending metadata reaches the same frame before publication"
    );
    assert!(reset.is_empty());
    assert_eq!(restarted, [4_000]);
}

#[test]
fn pending_native_windows_handoff_to_the_published_frame_without_double_counting() {
    let (mut view, gate, initial) = held_view(true);
    let mut prints = vec![print(1, 1_001, 100, 2, Side::Buy)];
    view.record_trade(&prints[0]);
    let _ = frame(&mut view, &prints);
    initial.release();
    view.flush_for_test();
    let held = gate.hold(Phase::Applying);
    for trade in [
        print(2, 1_017, 100, 3, Side::Sell),
        print(3, 1_099, 100, 5, Side::Buy),
    ] {
        view.record_trade(&trade);
        prints.push(trade);
    }
    held.reached();
    let before = frame(&mut view, &prints).expect("the published prefix plus pending suffix");
    let pending_marks = tape(&before);
    held.release();
    view.flush_for_test();
    let after = frame(&mut view, &prints).expect("the worker now owns every print");
    let after_marks = tape(&after);
    assert_eq!(
        pending_marks, after_marks,
        "publishing must not resize, move, split or duplicate a dot"
    );
    assert_eq!(
        after_marks.len(),
        1,
        "all prints share one native 100 ms window and price"
    );
    assert_eq!(after_marks[0].quantity, Decimal::from(10));
    assert_eq!(after_marks[0].buy_quantity, Decimal::from(7));
    assert_eq!(after_marks[0].timestamp_quantity, Decimal::from(10_548));
    assert_eq!(after_marks[0].agg_ids, vec![1, 2, 3]);
}

#[test]
fn a_pending_new_price_extreme_is_in_the_fit_before_any_worker_publication() {
    let (mut view, gate, initial) = held_view(true);
    let first = print(1, 1_001, 100, 1, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    let held = gate.hold(Phase::Applying);
    let next = print(2, 1_101, 200, 2, Side::Sell);
    view.record_trade(&next);
    held.reached();
    view.set_replay_clock_at(next.timestamp_ms, Some(next.timestamp_ms), None);
    let fit_before_projection = view.tape_price_range();
    let shown = frame(&mut view, &[first, next]);
    held.release();
    assert_eq!(fit_before_projection, Some((100.0, 200.0)));
    assert_eq!(
        tape(&shown.unwrap())
            .iter()
            .map(|mark| mark.quantity)
            .sum::<Decimal>(),
        Decimal::from(3)
    );
}

#[test]
fn ordinary_btc_style_views_keep_the_existing_worker_publication_contract() {
    let (mut view, _, hold) = held_view(false);
    let trade = print(1, 1_001, 100, 1, Side::Buy);
    view.record_trade(&trade);
    let immediate = frame(&mut view, &[trade]);
    hold.release();
    assert!(
        immediate.is_none(),
        "the synchronous bridge is opt-in tape behavior only"
    );
}

#[test]
fn reentering_tape_mode_never_uses_a_legacy_dot_window_for_the_pending_print() {
    let (mut view, gate, initial) = held_view(false);
    let first = print(1, 1_001, 100, 1, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    let held = gate.hold(Phase::Applying);
    let before = view.config.clone();
    view.config.live_lane.tape_only = true;
    view.commit_config_changes(before);
    held.reached();
    let next = print(2, 1_101, 105, 2, Side::Sell);
    view.record_trade(&next);
    let shown = frame(&mut view, &[first, next]);
    held.release();
    let shown = shown.expect("enabling tape can draw before its config is published");
    assert_eq!(shown.volume_dots.as_ref().unwrap().tape_window_ms, 100);
    assert!(
        shown
            .tape_projection()
            .aggressions
            .iter()
            .any(|mark| mark.live && mark.agg_ids.contains(&2) && mark.x == 1.0)
    );
}

#[test]
fn metatrader_reconnect_ids_cannot_acknowledge_an_unpublished_new_print() {
    let (mut view, gate, initial) = held_view(true);
    let first = print(100_000, 1_001, 100, 2, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    // MT5 bridge reconnection preserves the chart but restarts trade IDs.
    let held = gate.hold(Phase::Applying);
    let reconnected = print(1, 1_101, 105, 3, Side::Sell);
    view.record_trade(&reconnected);
    held.reached();
    let prints = [first, reconnected];
    let immediate = frame(&mut view, &prints);
    held.release();
    let immediate = tape(&immediate.unwrap());
    assert_eq!(
        immediate.iter().map(|mark| mark.quantity).sum::<Decimal>(),
        Decimal::from(5)
    );
    assert!(
        immediate
            .iter()
            .any(|mark| mark.agg_ids == [1] && mark.quantity == Decimal::from(3))
    );
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert_eq!(
        immediate, settled,
        "the receipt is an owner ordinal, never a venue ID"
    );
    assert!(view.pane_tape.pending().is_empty());
}

#[test]
fn worker_publication_before_the_next_layout_keeps_an_extreme_print() {
    let (mut view, _, initial) = held_view(true);
    let first = print(1, 1_001, 100, 2, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    let extreme = print(2, 1_101, 1_000, 3, Side::Sell);
    view.record_trade(&extreme);
    // Let the real worker rebuild against its OLD 90..210 price range.
    view.worker.flush();
    let current = frame(&mut view, &[first, extreme]).unwrap();
    let fit = view.tape_price_range();
    let marks = tape(&current);
    assert_eq!(
        marks.iter().map(|mark| mark.quantity).sum::<Decimal>(),
        Decimal::from(5)
    );
    assert!(
        marks
            .iter()
            .any(|mark| mark.agg_ids == [2] && mark.price == Decimal::from(1_000))
    );
    assert_eq!(fit, Some((100.0, 1_000.0)));
}

#[test]
fn a_cap_over_the_protected_live_half_keeps_its_prints_on_both_frames() {
    let (mut view, gate, initial) = held_view(true);
    let before = view.config.clone();
    view.config.max_aggressions = 2;
    view.commit_config_changes(before);
    let mut prints = vec![
        print(1, 1_001, 100, 1, Side::Buy),
        print(2, 1_017, 101, 2, Side::Sell),
    ];
    for trade in &prints {
        view.record_trade(trade);
    }
    let _ = frame(&mut view, &prints);
    initial.release();
    view.flush_for_test();
    let held = gate.hold(Phase::Applying);
    let next = print(3, 1_101, 105, 3, Side::Buy);
    view.record_trade(&next);
    prints.push(next);
    held.reached();
    let immediate = tape(&frame(&mut view, &prints).unwrap());
    let immediate_range = view.tape_price_range();
    held.release();
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert_eq!(
        immediate, settled,
        "the pending mirror evicts what the worker evicts"
    );
    assert_eq!(immediate_range, Some((100.0, 105.0)));
    assert_eq!(view.tape_price_range(), immediate_range);
    assert_eq!(
        settled
            .iter()
            .map(|c| c.agg_ids.clone())
            .collect::<Vec<_>>(),
        vec![vec![1], vec![2], vec![3]],
        "the count cap leaves the live half's prints"
    );
}

#[test]
fn an_acknowledged_subfloor_prefix_counts_when_pending_volume_crosses_the_floor() {
    let (mut view, gate, initial) = held_view(true);
    let before = view.config.clone();
    view.config.bubbles.min_quantity = 10.0;
    view.commit_config_changes(before);
    let first = print(1, 1_001, 100, 6, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    let hidden = frame(&mut view, std::slice::from_ref(&first)).unwrap();
    assert!(
        tape(&hidden).is_empty(),
        "the prefix alone is below the floor"
    );
    assert!(
        view.pane_tape.pending().is_empty(),
        "the worker acknowledged the prefix"
    );

    let held = gate.hold(Phase::Applying);
    let next = print(2, 1_017, 100, 6, Side::Sell);
    view.record_trade(&next);
    held.reached();
    let prints = [first, next];
    let immediate = tape(&frame(&mut view, &prints).unwrap());
    held.release();
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert_eq!(
        settled.len(),
        1,
        "the native cell now crosses the display floor"
    );
    assert_eq!(settled[0].quantity, Decimal::from(12));
    assert_eq!(settled[0].buy_quantity, Decimal::from(6));
    assert_eq!(settled[0].agg_ids, vec![1, 2]);
    assert_eq!(
        immediate, settled,
        "acknowledged hidden facts must join the pending suffix on the first frame"
    );
}

fn book_snapshot(generation: u64, effective_at_ms: i64) -> DepthEvent {
    use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};

    DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation,
        observed_at_ms: effective_at_ms + 1,
        effective_at_ms,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(100)).unwrap()],
            vec![BookLevel::new(Decimal::from(101), Decimal::from(100)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    }
}

fn without_book_generation(mut marks: Vec<AggressionCluster>) -> Vec<AggressionCluster> {
    for mark in &mut marks {
        mark.generation = None;
    }
    marks
}

#[test]
fn a_book_covered_pending_suffix_keeps_the_same_native_dot_on_handoff() {
    let (mut view, gate, initial) = held_view(true);
    view.set_enabled(true, 7);
    view.handle_depth_event(book_snapshot(7, 999));
    let first = print(1, 1_001, 100, 2, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();
    let prefix = tape(&frame(&mut view, std::slice::from_ref(&first)).unwrap());
    assert_eq!(prefix.len(), 1);
    assert_eq!(
        prefix[0].generation,
        Some(7),
        "the fixture has live book coverage"
    );
    assert!(view.pane_tape.pending().is_empty());

    let held = gate.hold(Phase::Applying);
    let next = print(2, 1_017, 100, 3, Side::Sell);
    view.record_trade(&next);
    held.reached();
    let prints = [first, next];
    let immediate = tape(&frame(&mut view, &prints).unwrap());
    held.release();
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert_eq!(immediate.len(), 1);
    assert_eq!(
        immediate[0].generation, None,
        "unvalidated pending coverage stays provisional"
    );
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].generation, Some(7));
    assert_eq!(settled[0].quantity, Decimal::from(5));
    assert_eq!(settled[0].buy_quantity, Decimal::from(2));
    assert_eq!(settled[0].agg_ids, vec![1, 2]);
    assert_eq!(
        without_book_generation(immediate),
        without_book_generation(settled),
        "validated book attribution must not move, resize, split or recolor the tape dot"
    );
}

#[test]
fn queued_book_generation_changes_leave_tape_facts_stable_and_legacy_keys_separate() {
    use quantick_orderbook::BookDelta;

    for tape_only in [true, false] {
        let (mut view, gate, initial) = held_view(tape_only);
        view.set_enabled(true, 7);
        view.handle_depth_event(book_snapshot(7, 299_999));
        // Align recording with every legacy ladder window so retention is not the subject.
        let first = print(1, 300_000, 100, 2, Side::Buy);
        view.record_trade(&first);
        // Keep the first print inside generation 7 after its replacement opens a gap.
        view.handle_depth_event(DepthEvent::Update {
            symbol: "WINV26".to_owned(),
            generation: 7,
            event_time_ms: 300_005,
            delta: BookDelta::new(11, 11, Vec::new(), Vec::new()),
        });
        let _ = frame(&mut view, std::slice::from_ref(&first));
        initial.release();
        view.flush_for_test();
        let prefix = tape(&frame(&mut view, std::slice::from_ref(&first)).unwrap());
        assert_eq!(prefix.len(), 1);
        assert_eq!(prefix[0].generation, Some(7));

        let held = gate.hold(Phase::Applying);
        view.handle_depth_event(book_snapshot(8, 300_010));
        let next = print(2, 300_017, 100, 3, Side::Sell);
        view.record_trade(&next);
        held.reached();
        let prints = [first, next];
        let immediate = tape(&frame(&mut view, &prints).unwrap());
        held.release();
        view.flush_for_test();
        let settled = tape(&frame(&mut view, &prints).unwrap());
        if tape_only {
            assert_eq!(immediate.len(), 1);
            assert_eq!(immediate[0].generation, None);
            assert_eq!(settled.len(), 1);
            assert_eq!(
                settled[0].generation, None,
                "mixed validated generations are not attributed to either book"
            );
            assert_eq!(settled[0].quantity, Decimal::from(5));
            assert_eq!(settled[0].buy_quantity, Decimal::from(2));
            assert_eq!(settled[0].agg_ids, vec![1, 2]);
            assert_eq!(
                immediate, settled,
                "book generation cannot change native tape geometry or source facts"
            );
        } else {
            assert_eq!(
                settled.len(),
                2,
                "ordinary lanes preserve book-generation grouping"
            );
            assert_eq!(
                settled
                    .iter()
                    .map(|mark| mark.generation)
                    .collect::<Vec<_>>(),
                vec![Some(7), Some(8)]
            );
            assert_eq!(
                settled.iter().map(|mark| mark.quantity).sum::<Decimal>(),
                Decimal::from(5)
            );
        }
    }
}

#[test]
fn a_subfloor_price_extreme_keeps_the_same_fit_after_worker_acknowledgement() {
    let (mut view, gate, initial) = held_view(true);
    let before = view.config.clone();
    view.config.bubbles.min_quantity = 10.0;
    view.commit_config_changes(before);
    let first = print(1, 1_001, 100, 10, Side::Buy);
    view.record_trade(&first);
    let _ = frame(&mut view, std::slice::from_ref(&first));
    initial.release();
    view.flush_for_test();

    let held = gate.hold(Phase::Applying);
    let extreme = print(2, 1_101, 200, 6, Side::Sell);
    view.record_trade(&extreme);
    held.reached();
    view.set_replay_clock_at(extreme.timestamp_ms, Some(extreme.timestamp_ms), None);
    let immediate_range = view.tape_price_range();
    let prints = [first, extreme];
    let immediate = tape(&frame(&mut view, &prints).unwrap());
    held.release();
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert!(view.pane_tape.pending().is_empty());
    assert_eq!(immediate, settled);
    assert_eq!(
        settled.len(),
        1,
        "the extreme print is below the display floor"
    );
    assert_eq!(settled[0].price, Decimal::from(100));
    assert_eq!(immediate_range, Some((100.0, 200.0)));
    assert_eq!(
        view.tape_price_range(),
        immediate_range,
        "acknowledgement cannot shrink away a recent factual price"
    );
}

#[test]
fn worker_byte_eviction_cannot_resurrect_a_partial_window_in_the_pending_frame() {
    let (mut view, gate, initial) = held_view(true);
    let before = view.config.clone();
    view.config.max_history_bytes = 1_024;
    view.config.max_aggressions = 10_000;
    view.commit_config_changes(before);
    let mut prints: Vec<_> = (1..=32)
        .map(|id| print(id, 1_000 + id as i64, 100 + id as i64, 1, Side::Buy))
        .collect();
    for trade in &prints {
        view.record_trade(trade);
    }
    let _ = frame(&mut view, &prints);
    initial.release();
    view.flush_for_test();
    let prefix = tape(&frame(&mut view, &prints).unwrap());
    assert!(
        view.published().health.aggressions_evicted > 0,
        "the byte budget, not count or time retention, evicted facts"
    );
    assert!(
        prefix.is_empty(),
        "the canonical projector excludes the partly evicted native window"
    );
    assert!(view.pane_tape.pending().is_empty());

    let held = gate.hold(Phase::Applying);
    let next = print(33, 1_090, 180, 3, Side::Sell);
    view.record_trade(&next);
    prints.push(next);
    held.reached();
    let immediate = tape(&frame(&mut view, &prints).unwrap());
    held.release();
    view.flush_for_test();
    let settled = tape(&frame(&mut view, &prints).unwrap());
    assert!(settled.is_empty());
    assert_eq!(
        immediate, settled,
        "a new suffix in an excluded window cannot bypass the worker byte horizon"
    );
}

/// The stages the pane marks itself, and the shell's laps reaching the
/// health summary once the next frame opens.
#[test]
fn a_frame_marks_its_request_and_pending_tape_and_reports_closed_frames() {
    let (mut view, _, _held) = held_view(true);
    let prints = [print(1, 1_001, 100, 2, Side::Buy)];
    view.record_trade(&prints[0]);
    let mut marks: Vec<(FrameStage, Option<usize>)> = Vec::new();
    let _ = marked_frame(&mut view, &prints, &mut marks);
    assert_eq!(
        marks,
        [
            (FrameStage::Request, None),
            (FrameStage::PendingTape, Some(1))
        ],
        "one pending print"
    );

    let mut laps = FrameLaps::default();
    laps.add(
        FrameStage::Paint,
        std::time::Duration::from_millis(4),
        Some(9),
    );
    view.record_stages(&laps);
    assert!(view.frame_stages().is_empty(), "the frame is still open");
    let _ = frame(&mut view, &prints);
    let stages = view.frame_stages();
    assert_eq!(stages.len(), 1);
    assert_eq!(
        (stages[0].stage, stages[0].primitives),
        (FrameStage::Paint, Some(9))
    );
}

/// A past tape stands for `frame`'s prints over `[from_ms, until_ms)`.
fn past_tape_of(frame: &VisibleOrderflow, from_ms: i64, until_ms: i64) -> Arc<PastTape> {
    use quantick_orderflow::projection::{PastHeat, PriceWindow};
    let prices = PriceWindow::new(Decimal::from(90), Decimal::from(210)).unwrap();
    let grouping = frame.projection.effective_grouping;
    Arc::new(PastTape {
        end_ms: until_ms,
        window_ms: until_ms - from_ms,
        block_ms: until_ms - from_ms,
        from_ms,
        until_ms,
        settled_through_ms: until_ms,
        retained_from_ms: Some(from_ms),
        rungs: (100, 1),
        projection: Arc::clone(&frame.projection),
        heat: Arc::new(PastHeat::empty(from_ms, until_ms, prices, grouping)),
    })
}

/// Held and dragged while the worker publishes no past tape, the pane keeps
/// drawing the last one; live and a new epoch drop it.
#[test]
fn a_held_tape_keeps_its_last_past_tape_while_none_is_published() {
    let (mut view, _, hold) = held_view(true);
    let prints: Vec<_> = (0..40_i64)
        .map(|step| {
            let id = u64::try_from(step).unwrap() + 1;
            print(id, 1_000 + step * 500, 100 + step % 5, 1, Side::Buy)
        })
        .collect();
    for trade in &prints {
        view.record_trade(trade);
    }
    let shown = frame(&mut view, &prints).expect("the pending tape draws");
    view.published.frame = Some(Arc::clone(&shown));
    view.set_tape_end(TapeEnd::Past { end_ms: 15_000 });
    assert!(!view.tape_end().is_live(), "the tape is held");
    let past = past_tape_of(&shown, 0, 20_000);
    view.published.past_tape = Some(Arc::clone(&past));
    for step in 1..=10 {
        view.pan_tape(8.0, 640.0);
        view.sync_published();
        let kept = view.published.past_tape.as_ref();
        assert!(
            kept.is_some_and(|kept| Arc::ptr_eq(kept, &past)),
            "step {step}: the drag never blanks the held tape"
        );
    }
    view.reset_pending_tape();
    view.sync_published();
    assert!(view.published.past_tape.is_none(), "a new epoch drops it");
    view.published.past_tape = Some(past);
    view.set_tape_end(TapeEnd::Live);
    view.sync_published();
    assert!(view.published.past_tape.is_none(), "live drops it");
    hold.release();
}
