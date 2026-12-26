//! The first visible tape frame must not depend on worker scheduling.
use super::super::*;
use super::pane_on;
use quantick_backpressure::progress::{
    Phase, WorkerProgress,
    test_support::{Gate, Hold},
};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_engine::Side;
use quantick_engine::bar_registry::definitions::TICK;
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
        [(FrameStage::Request, None), (FrameStage::PendingTape, None)],
        "the pending tape counts no primitives"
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

/// Trader 2026-12-21, BTCUSDT: each drag of a held tape counted pending
/// tape blinks. A print the worker publishes leaves the pending tape for the
/// frame that draws it, so no mark goes: forty frames of a held drag with
/// thirty prints a frame count none, the worker stalled and replying mid-drag.
#[test]
fn a_held_drag_counts_no_pending_tape_blink() {
    for replying in [false, true] {
        let (mut view, _, hold) = held_view(true);
        let mut prints: Vec<Trade> = Vec::new();
        let mut hold = Some(hold);
        for step in 0..40_i64 {
            for _ in 0..30 {
                let id = prints.len() as u64 + 1;
                let at = 1_000 + i64::try_from(id).unwrap() * 10;
                prints.push(print(id, at, 100 + at % 7, 1, Side::Buy));
                view.record_trade(prints.last().unwrap());
            }
            if step == 1 {
                view.set_tape_end(TapeEnd::Past { end_ms: 1_200 });
            } else if step > 1 {
                view.pan_tape(if step % 10 < 5 { 4.0 } else { -4.0 }, 640.0);
            }
            if replying && step == 20 {
                hold.take().unwrap().release();
                let replied = (0..500).any(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    view.sync_published();
                    view.pane_tape.pending().len() < prints.len()
                });
                assert!(replied, "the worker replies mid-drag");
            }
            let mut marks: Vec<(FrameStage, Option<usize>)> = Vec::new();
            let _ = marked_frame(&mut view, &prints, &mut marks);
            let mut laps = FrameLaps::default();
            for (stage, primitives) in marks {
                laps.add(stage, std::time::Duration::ZERO, primitives);
            }
            view.record_stages(&laps);
        }
        let _ = frame(&mut view, &prints);
        let pending = (view.frame_stages().into_iter())
            .find(|reading| reading.stage == FrameStage::PendingTape)
            .expect("the pending tape stage ran");
        assert_eq!(pending.frames, 40, "replying {replying}");
        assert_eq!(pending.blinks, 0, "replying {replying}: no blink");
        if let Some(hold) = hold {
            hold.release();
        }
    }
}

const TAPE_MS: i64 = 900_000;

/// A frame of the 15-minute tape `prints` stand in, at `now`.
fn tape_frame(
    view: &mut OrderflowPane<TestThreads>,
    prints: &[Trade],
    now: i64,
) -> Arc<VisibleOrderflow> {
    let mut partial = Bar::opened_by(&prints[0]);
    for trade in &prints[1..] {
        partial.extend(trade);
    }
    view.set_replay_clock_at(now, Some(now), None);
    view.project_visible(
        VisibleBarTimeline::new(prints.len() as u64, 0, &[], Some(&partial)),
        true,
        true,
        Some(TAPE_MS),
        (90.0, 210.0),
        Some(PaneGeometry {
            px_per_bar: 10.0,
            lane_width_px: 640.0,
            lane_window_ms: TAPE_MS,
            height_px: 400.0,
            lane_bars: vec![(partial.open_time, partial.close_time)],
        }),
        &mut (),
    )
    .expect("the pending tape draws")
}

/// `frame` with a book on its lane: a band every 30 s over the lane's clock.
fn with_lane_book(frame: &VisibleOrderflow, now: i64) -> Arc<VisibleOrderflow> {
    use quantick_orderflow::projection::{HeatmapCell, PriceWindow};
    let mut projection = (*frame.projection).clone();
    let regions = frame.slot_count as f64;
    let (lane_x0, lane_width) = ((regions - 1.0) / regions, 1.0 / regions);
    projection.lane_ms = Some((now - TAPE_MS, now));
    projection.price_window = PriceWindow::new(Decimal::from(90), Decimal::from(210));
    projection.cells = Arc::new(
        (0..30)
            .map(|step| HeatmapCell {
                generation: 1,
                side: quantick_orderflow::RestingSide::Bid,
                price_bucket: Decimal::from(95),
                quantity: Decimal::from(10 + step),
                x0: lane_x0 + lane_width * f64::from(step) / 30.0,
                x1: lane_x0 + lane_width * f64::from(step + 1) / 30.0,
                y0: 0.9,
                y1: 0.92,
                intensity: 0.5,
                alpha: 1.0,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            })
            .collect(),
    );
    Arc::new(VisibleOrderflow {
        projection: Arc::new(projection),
        ..frame.clone()
    })
}

/// `frame` laid out on a tape 640 px wide, right of the divider at 640.
fn tape_layout<'a>(
    frame: &VisibleOrderflow,
    viewport: &'a quantick_chart::viewport::Viewport,
) -> quantick_chart::flow_geometry::ProjectedLayout<'a> {
    use quantick_chart::flow_geometry::{FlowRect, ProjectedLayout};
    let chart = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 1_280.0,
        bottom: 400.0,
    };
    ProjectedLayout::new(chart, viewport, 1, 0, frame.slot_count, 640.0)
}

/// The tape's dots on the lane as the pane paints `frame` now.
fn dots_painted(view: &OrderflowPane<TestThreads>, frame: &VisibleOrderflow) -> usize {
    use quantick_orderflow::config::theme::OrderflowRenderStyle;
    let viewport = quantick_chart::viewport::Viewport::new();
    let style = OrderflowRenderStyle::from_config(&view.config, [0, 0, 0, 255]);
    let layout = tape_layout(frame, &viewport);
    let pass = view.bubble_pass(frame, layout, style, ((90.0, 210.0), false));
    let painted = view.painted_bubbles(&pass);
    painted
        .tape()
        .map_or(0, |tape| tape.marks.iter().filter(|mark| mark.live).count())
}

/// The tape as the depth pass paints `frame` now: its dots, the heat boxes
/// on the lane, and the lane's pixels showing no book: no heat box over them,
/// or a gap's grey fill.
fn painted_tape(
    view: &OrderflowPane<TestThreads>,
    frame: &VisibleOrderflow,
) -> (usize, usize, f32) {
    use quantick_appearance::scene::ScenePrim;
    use quantick_chart::flow_scene::pane::{DepthPass, depth_layers};
    use quantick_orderflow::config::theme::OrderflowRenderStyle;
    let dots = dots_painted(view, frame);
    let viewport = quantick_chart::viewport::Viewport::new();
    let style = OrderflowRenderStyle::from_config(&view.config, [0, 0, 0, 255]);
    let held = view.held_heat(frame);
    let layers = depth_layers(
        &DepthPass {
            frame,
            layout: tape_layout(frame, &viewport),
            style: &style,
            kept: view.kept_flow(held.as_ref()),
            tape_live: view.tape_end().is_live(),
            pointer: None,
            bbo_lines: false,
            price_range: (90.0, 210.0),
            bubbles: None,
            pixels_per_point: 1.0,
        },
        &mut (),
    );
    let (mut heat, mut grey) = (Vec::new(), 0.0);
    for layer in &layers {
        let clip = layer
            .clip
            .map_or((0.0, 1_280.0), |clip| (clip.left, clip.right));
        let on_lane = |[x0, _, x1, _]: [f32; 4]| {
            let span = (x0.max(clip.0).max(640.0), x1.min(clip.1).min(1_280.0));
            (span.1 > span.0).then_some(span)
        };
        for prim in &layer.prims {
            match prim {
                ScenePrim::Quads(quads) => {
                    heat.extend(quads.0.iter().filter_map(|quad| on_lane(quad.rect)));
                }
                ScenePrim::Rect(rect, ..) => {
                    grey += on_lane(*rect).map_or(0.0, |(x0, x1)| x1 - x0);
                }
                _ => {}
            }
        }
    }
    let bands = heat.len();
    heat.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut reached, mut bare) = (640.0_f32, 0.0);
    for (from, to) in heat {
        bare += (from - reached).max(0.0);
        reached = reached.max(to);
    }
    (dots, bands, bare + (1_280.0 - reached).max(0.0) + grey)
}

/// Trader 2026-12-21: leaving live blanked the tape for seconds, and a drag
/// or zoom showed prints without their book. With the worker replying
/// nothing, the tape held five minutes back and dragged and zoomed forty
/// frames keeps the dots and the bands it drew, every stretch of the lane
/// drawn, never pending, and projects its dots only once still.
#[test]
fn leaving_live_and_dragging_never_paints_the_tape_bare() {
    let (mut view, _, hold) = held_view(true);
    view.set_enabled(true, 7);
    view.set_live_lane_window(LaneWindow::Fixed { ms: TAPE_MS });
    let prints: Vec<_> = (0..180_i64)
        .map(|step| {
            let id = u64::try_from(step).unwrap() + 1;
            print(
                id,
                1_000 + step * 5_000,
                100 + step % 7,
                1 + step % 3,
                Side::Buy,
            )
        })
        .collect();
    for trade in &prints {
        view.record_trade(trade);
    }
    let now = prints.last().unwrap().timestamp_ms;
    let live = tape_frame(&mut view, &prints, now);
    // The live tape's dots land once its rebuild beside the frame does.
    let landed = (0..500).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        dots_painted(&view, &live) > 0
    });
    assert!(landed, "the live tape draws dots");
    let projections = view.tape_projections();
    // The frame the worker published last, its lane's book on it.
    view.published.frame = Some(with_lane_book(&live, now));
    view.set_tape_end(TapeEnd::Past {
        end_ms: now - 300_000,
    });
    assert!(!view.tape_end().is_live(), "the tape is held");
    let mut zoom = TAPE_MS;
    for step in 0..=40 {
        if step % 5 == 4 {
            zoom = if zoom == TAPE_MS {
                TAPE_MS / 2
            } else {
                TAPE_MS
            };
            view.set_live_lane_window(LaneWindow::Fixed { ms: zoom });
        } else if step > 0 {
            view.pan_tape(6.0, 640.0);
        }
        let frame = tape_frame(&mut view, &prints, now);
        assert!(
            view.published.past_tape.is_none(),
            "the worker replies nothing"
        );
        let (dots, bands, bare) = painted_tape(&view, &frame);
        assert!(dots > 0, "frame {step} draws dots");
        assert!(bands > 0, "frame {step} draws bands");
        assert!(bare < 1.0, "frame {step} leaves {bare} px of the lane bare");
    }
    assert_eq!(
        view.tape_projections(),
        projections,
        "a held tape with no past projects nothing"
    );
    hold.release();
}

/// A tape over an hour of `prints` and their recorded book, both published
/// by the worker, which is then stalled; held five minutes back when `held`,
/// its book time-averaged, with insets beside the dots, when `averaged`.
fn recorded_tape(
    prints: &[Trade],
    (held, averaged): (bool, bool),
) -> (OrderflowPane<TestThreads>, Hold, i64) {
    use quantick_orderbook::{BookDelta, BookLevel};
    let (mut view, gate, hold) = held_view(true);
    view.set_enabled(true, 7);
    let before = view.config.clone();
    view.config.live_lane.depth_time_averaging = averaged;
    view.commit_config_changes(before);
    view.set_live_lane_window(LaneWindow::Fixed { ms: TAPE_MS });
    view.handle_depth_event(book_snapshot(7, 999));
    hold.release();
    for (step, trade) in (0_u64..).zip(prints) {
        let resting = Decimal::from(100 + trade.agg_id % 5);
        view.handle_depth_event(DepthEvent::Update {
            symbol: "WINV26".to_owned(),
            generation: 7,
            event_time_ms: trade.timestamp_ms,
            delta: BookDelta::new(
                11 + step,
                11 + step,
                vec![BookLevel::new(Decimal::from(99), resting).unwrap()],
                vec![],
            ),
        });
        view.record_trade(trade);
        // Within what the worker's queue holds.
        if step % 60 == 0 {
            view.flush_for_test();
        }
    }
    view.flush_for_test();
    let now = prints.last().unwrap().timestamp_ms;
    if held {
        let _ = tape_frame(&mut view, prints, now);
        view.flush_for_test();
        view.set_tape_end(TapeEnd::Past {
            end_ms: now - 300_000,
        });
        assert!(!view.tape_end().is_live(), "the tape is held");
    }
    let whole = (0..500).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let frame = tape_frame(&mut view, prints, now);
        view.flush_for_test();
        let (dots, _, bare) = painted_tape(&view, &frame);
        dots > 0 && bare < 1.0
    });
    assert!(
        whole,
        "held {held}, averaged {averaged}: the settled tape is whole"
    );
    let stall = gate.hold(Phase::Applying);
    let _ = tape_frame(&mut view, prints, now);
    stall.reached();
    (view, stall, now)
}

/// A print every five seconds for an hour.
fn hour_of_prints() -> Vec<Trade> {
    (0..720_i64)
        .map(|step| {
            let id = u64::try_from(step).unwrap() + 1;
            let price = 100 + step % 7;
            print(id, 1_000 + step * 5_000, price, 1 + step % 3, Side::Buy)
        })
        .collect()
}

/// Trader 2026-12-21, BTCUSDT: every wheel notch, a zoom dragged on the
/// time axis and a fast drag flashed the tape grey and dropped its dots.
/// Forty frames of each over recorded trades and book, the worker stalled and
/// replying mid-gesture, paint heat over every pixel of the lane, no grey,
/// and dots wherever the worker ever sent the pane the window's prints: past
/// those a fling has the carried book, and no dot is made up.
#[test]
fn zooming_and_flinging_never_paints_the_tape_grey_nor_drops_its_dots() {
    let prints = hour_of_prints();
    type Gesture = fn(&mut OrderflowPane<TestThreads>, i64);
    let wheel: Gesture = |view, step| view.zoom_live_lane(if step % 10 < 5 { 1.25 } else { 0.8 });
    let axis: Gesture = |view, step| view.zoom_live_lane(if step % 20 < 10 { 1.03 } else { 0.97 });
    let fling: Gesture = |view, step| {
        view.pan_tape(if step % 20 < 10 { 80.0 } else { -80.0 }, 640.0);
    };
    let mut broken = Vec::new();
    for (name, held, gesture) in [
        ("held wheel", true, wheel),
        ("held axis zoom", true, axis),
        ("held fling", true, fling),
        ("live wheel", false, wheel),
        ("live axis zoom", false, axis),
        ("live fling", false, fling),
    ] {
        for (replying, averaged) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut view, stall, now) = recorded_tape(&prints, (held, averaged));
            let mut stall = Some(stall);
            let shown = |view: &OrderflowPane<TestThreads>, frame: &VisibleOrderflow| {
                let edge = view.tape_edge(frame).expect("the tape's clock");
                (edge.now_ms - edge.window_ms, edge.now_ms)
            };
            let before = tape_frame(&mut view, &prints, now);
            let mut asked = shown(&view, &before);
            let mut sent = vec![asked];
            for step in 0..40 {
                gesture(&mut view, step);
                if replying && step == 20 {
                    stall.take().unwrap().release();
                }
                if replying && step >= 20 && step % 3 == 0 {
                    view.flush_for_test();
                    sent.push(asked);
                }
                let frame = tape_frame(&mut view, &prints, now);
                asked = shown(&view, &frame);
                let (dots, bands, bare) = painted_tape(&view, &frame);
                let edge = (asked.1 - asked.0) / 20;
                let has_dots = prints.iter().map(|print| print.timestamp_ms).any(|at| {
                    (asked.0 + edge..=asked.1 - edge).contains(&at)
                        && sent
                            .iter()
                            .any(|&(from, until)| (from + edge..=until - edge).contains(&at))
                });
                if (dots == 0 && has_dots) || bands == 0 || bare >= 1.0 {
                    broken.push(format!(
                        "{name}, averaged {averaged}, replying {replying}, frame {step}: {dots} dots, {bands} bands, {bare} px bare"
                    ));
                }
            }
            if let Some(stall) = stall {
                stall.release();
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// While the worker still folds the held window in pieces, its past tape
/// names whole blocks but holds only the prints nearest the edge, or none:
/// the dots drawn on the rest of the window stay, at rest and dragged most
/// of a window back.
#[test]
fn a_past_tape_still_folding_never_drops_the_dots_drawn() {
    let prints = hour_of_prints();
    for (row, folded_ms, step_px) in [
        ("still, the edge folded", 60_000, 0.0),
        ("still, a quiet edge", 0, 0.0),
        ("dragged, the edge folded", 60_000, 96.0),
        ("dragged, a quiet edge", 0, 96.0),
    ] {
        let (mut view, stall, now) = recorded_tape(&prints, (true, false));
        let settled = tape_frame(&mut view, &prints, now);
        let drawn = dots_painted(&view, &settled);
        let whole = view.published.past_tape.clone().expect("a settled past");
        let end_ms = now - 300_000 - if step_px > 0.0 { 540_000 } else { 0 };
        let mut projection = (*whole.projection).clone();
        (projection.aggressions)
            .retain(|mark| (end_ms - folded_ms..end_ms).contains(&mark.last_timestamp_ms));
        // As the worker publishes a fold going on ([`PastTape::is_partial`]).
        let folding = Arc::new(PastTape {
            settled_through_ms: i64::MIN,
            from_ms: whole.from_ms - 2 * TAPE_MS,
            projection: Arc::new(projection),
            ..(*whole).clone()
        });
        assert!(folding.is_partial());
        for step in 1..=8 {
            let moves = step_px > 0.0 && step <= 4;
            if moves {
                view.pan_tape(step_px, 640.0);
            }
            let frame = tape_frame(&mut view, &prints, now);
            // The mailbox of the stalled worker still holds the whole one.
            view.published.past_tape = Some(Arc::clone(&folding));
            let dots = dots_painted(&view, &frame);
            // Four steps of 96 px leave 40 % of a 640 px window drawn.
            let kept = if step_px > 0.0 { drawn * 3 / 10 } else { drawn };
            assert!(dots >= kept, "{row}, frame {step}: {dots} dots of {drawn}");
        }
        stall.release();
    }
}

/// The marks on the lane at some opacity, as the bubble pass paints `frame`.
fn lane_marks(view: &OrderflowPane<TestThreads>, frame: &VisibleOrderflow) -> usize {
    use quantick_appearance::scene::{ScenePrim, testkit::FixedMeasure};
    use quantick_chart::flow_scene::pane::bubble_layers;
    use quantick_orderflow::config::theme::OrderflowRenderStyle;
    let viewport = quantick_chart::viewport::Viewport::new();
    let style = OrderflowRenderStyle::from_config(&view.config, [0, 0, 0, 255]);
    let layout = tape_layout(frame, &viewport);
    let pass = view.bubble_pass(frame, layout, style, ((90.0, 210.0), false));
    let layers = bubble_layers(&pass, &view.painted_bubbles(&pass), &FixedMeasure, "+");
    let on_lane = layers
        .iter()
        .filter(|layer| (layer.clip).is_some_and(|clip| clip.left >= 640.0));
    let shown = |color: quantick_appearance::PremultipliedRgba| color.to_array()[3] > 0;
    (on_lane.flat_map(|layer| &layer.prims))
        .filter(|prim| match prim {
            ScenePrim::Circle(.., quantick_appearance::scene::Ink::Rgba(fill)) => shown(*fill),
            ScenePrim::Mesh(mesh) => mesh.vertices.iter().any(|(_, color)| shown(*color)),
            _ => false,
        })
        .count()
}

/// Trader 2026-12-22: choosing another bubble look emptied the tape. Every
/// change of look or grouping, live or held, the worker stalled and then
/// answering, keeps bubbles on the tape in every paint, never moves a held
/// tape, and ends on the new look alone.
#[test]
fn a_change_of_look_never_empties_the_tape_nor_leaves_the_past() {
    type Edit = fn(&mut HeatmapConfig);
    let prints = hour_of_prints();
    let changes: [(&str, [Edit; 2]); 3] = [
        (
            "volume dots off and on",
            [
                |config| config.volume_dots.enabled = false,
                |config| config.volume_dots.enabled = true,
            ],
        ),
        (
            "rows regrouped and back",
            [
                |config| config.max_aggression_primitives /= 2,
                |config| config.max_aggression_primitives *= 2,
            ],
        ),
        (
            "one after another",
            [
                |config| config.volume_dots.enabled = false,
                |config| config.max_aggression_primitives /= 2,
            ],
        ),
    ];
    let mut empty = Vec::new();
    for held in [false, true] {
        for (name, edits) in &changes {
            let (mut view, stall, now) = recorded_tape(&prints, (held, false));
            let end = view.tape_end();
            let mut stall = Some(stall);
            for (turn, edit) in edits.iter().enumerate() {
                view.edit_config(edit);
                for paint in 0..60 {
                    if paint == 8
                        && let Some(stall) = stall.take()
                    {
                        stall.release();
                    }
                    if paint >= 8 {
                        view.flush_for_test();
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    let frame = tape_frame(&mut view, &prints, now);
                    let (_, _, bare) = painted_tape(&view, &frame);
                    assert!(
                        bare < 1.0,
                        "{name}, held {held}, paint {paint}: {bare} px bare"
                    );
                    if lane_marks(&view, &frame) == 0 {
                        empty.push(format!("{name}, held {held}, turn {turn}, paint {paint}"));
                    }
                    assert_eq!(view.tape_end(), end, "{name}, held {held}: the end moved");
                }
                assert!(
                    view.outgoing.is_none(),
                    "{name}, held {held}: the old look goes"
                );
            }
        }
    }
    assert!(
        empty.is_empty(),
        "{} empty\n{}",
        empty.len(),
        empty.join("\n")
    );
}

/// A worker still owing the new look hides no print that arrived since.
#[test]
fn a_print_arriving_during_a_change_of_look_shows_at_once() {
    let prints = hour_of_prints();
    let (mut view, _stall, now) = recorded_tape(&prints, (false, false));
    view.edit_config(|config| config.volume_dots.enabled = false);
    let _ = tape_frame(&mut view, &prints, now);
    view.edit_config(|config| config.volume_dots.enabled = true);
    let frame = tape_frame(&mut view, &prints, now);
    let before = lane_marks(&view, &frame);
    let now = now + 5_000;
    let arrived = print(prints.len() as u64 + 1, now, 104, 9, Side::Sell);
    view.record_trade(&arrived);
    let frame = tape_frame(&mut view, &prints, now + 1_000);
    assert!(view.outgoing.is_some(), "the old look is still on screen");
    assert!(lane_marks(&view, &frame) > before);
}

/// A slider dragged over a setting the look does not turn on sends one change
/// a paint: each repaints the tape there is, and none restarts it.
#[test]
fn a_dragged_setting_never_restarts_the_tape() {
    let prints = hour_of_prints();
    let (mut view, _stall, now) = recorded_tape(&prints, (false, false));
    let epoch = view.pane_tape.pending().epoch();
    for _ in 0..10 {
        view.edit_config(|config| config.opacity *= 0.98);
        let frame = tape_frame(&mut view, &prints, now);
        assert!(lane_marks(&view, &frame) > 0);
    }
    assert_eq!(view.pane_tape.pending().epoch(), epoch);
    assert!(view.outgoing.is_none());
}

/// A setting that leaves every bubble its prints drops no dot of a held tape
/// while the worker folds its window again, its first pieces there before the
/// next paint. The new settings' own dots take over once the fold is whole.
#[test]
fn a_setting_changed_in_the_past_keeps_the_dots_while_the_window_folds_again() {
    let prints = hour_of_prints();
    type Edit = fn(&mut HeatmapConfig);
    let edits: [(&str, Edit); 2] = [
        ("averaged over time", |config| {
            config.live_lane.depth_time_averaging = true;
        }),
        ("gamma", |config| config.gamma *= 0.9),
    ];
    for (name, edit) in edits {
        let (mut view, stall, now) = recorded_tape(&prints, (true, false));
        stall.release();
        let settled = tape_frame(&mut view, &prints, now);
        let drawn = dots_painted(&view, &settled);
        let whole = view.published.past_tape.clone().expect("a settled past");
        let end_ms = now - 300_000;
        let mut projection = (*whole.projection).clone();
        let mut facts = (projection.tape_facts.as_deref().cloned()).expect("folded prints");
        facts.clusters = (facts.clusters.iter())
            .filter(|cell| cell.last_timestamp_ms >= end_ms - 60_000)
            .cloned()
            .collect();
        projection.tape_facts = Some(Arc::new(facts));
        let folding = Arc::new(PastTape {
            settled_through_ms: i64::MIN,
            projection: Arc::new(projection),
            ..(*whole).clone()
        });
        view.edit_config(edit);
        for paint in 0..8 {
            let frame = tape_frame(&mut view, &prints, now);
            view.published.past_tape = Some(Arc::clone(&folding));
            let dots = dots_painted(&view, &frame);
            assert!(dots >= drawn, "{name}, paint {paint}: {dots} of {drawn}");
        }
        let projections = view.tape_projections();
        let _ = tape_frame(&mut view, &prints, now);
        view.published.past_tape = Some(whole);
        assert_eq!(dots_painted(&view, &settled), drawn, "{name}");
        assert!(view.tape_projections() > projections, "{name}: drawn anew");
    }
}

/// Bubbles the trader hides leave a live tape: no dot drawn before stands in
/// for a projection that rightly holds none.
#[test]
fn hiding_both_sides_empties_a_live_tape() {
    let prints = hour_of_prints();
    let (mut view, stall, now) = recorded_tape(&prints, (false, false));
    let frame = tape_frame(&mut view, &prints, now);
    assert!(dots_painted(&view, &frame) > 0);
    stall.release();
    view.edit_config(|config| {
        config.show_buy_aggressions = false;
        config.show_sell_aggressions = false;
    });
    let emptied = (0..100).any(|_| {
        view.flush_for_test();
        std::thread::sleep(std::time::Duration::from_millis(1));
        let frame = tape_frame(&mut view, &prints, now);
        dots_painted(&view, &frame) == 0
    });
    assert!(emptied, "the dots hidden are still drawn");
}

/// A drag into the past right after a change of look still carries the live
/// lane's book: the frame of the look going out has it.
#[test]
fn a_drag_right_after_a_change_of_look_carries_the_live_book() {
    let prints = hour_of_prints();
    let (mut view, _stall, now) = recorded_tape(&prints, (false, false));
    let _ = tape_frame(&mut view, &prints, now);
    view.edit_config(|config| config.max_aggression_primitives /= 2);
    view.pan_tape(96.0, 640.0);
    let frame = tape_frame(&mut view, &prints, now);
    let (_, _, bare) = painted_tape(&view, &frame);
    assert!(bare < 1.0, "{bare} px bare");
}

/// A look with no tape of its own cannot stay in the past. The held tape shows
/// where it was until the worker answers for the live one.
#[test]
fn a_look_that_leaves_the_past_keeps_the_held_tape_until_it_is_replaced() {
    let prints = hour_of_prints();
    let (mut view, _stall, now) = recorded_tape(&prints, (true, false));
    view.edit_config(|config| {
        config.live_lane.native_tape = false;
        config.live_lane.tape_only = false;
        config.volume_dots.enabled = false;
    });
    for paint in 0..8 {
        let frame = tape_frame(&mut view, &prints, now);
        assert!(lane_marks(&view, &frame) > 0, "paint {paint}");
    }
    assert!(view.tape_end().is_live());
}

/// Trader 2026-12-22: the candles' bubbles went for a paint when a look FLOW
/// draws came back. The replaced ones stay until FLOW has every execution.
#[test]
fn flow_takes_the_candles_over_only_once_it_has_them_all() {
    let prints = hour_of_prints();
    let (mut view, stall, now) = recorded_tape(&prints, (false, false));
    let mut state = quantick_chart::state::ChartState::new(TICK.of(2));
    prints.iter().for_each(|print| state.ingest_live(print));
    let project = |view: &mut OrderflowPane<TestThreads>| {
        view.project_flow_executions(&state, 0..360, (640.0, 400.0), (90.0, 210.0), (0.0, 1.0));
    };
    view.edit_config(|config| {
        config.live_lane.tape_only = false;
        config.live_lane.native_tape = true;
        config.show_aggressions = true;
        config.volume_dots.enabled = false;
    });
    stall.release();
    let settled = (0..500).any(|_| {
        view.flush_for_test();
        std::thread::sleep(std::time::Duration::from_millis(1));
        let frame = tape_frame(&mut view, &prints, now);
        // The paint notes the style drawn.
        let _ = lane_marks(&view, &frame);
        view.outgoing.is_none()
    });
    assert!(settled, "the look without FLOW settles");
    view.edit_config(|config| config.volume_dots.enabled = true);
    let owes = |view: &OrderflowPane<TestThreads>| {
        view.shown_outgoing()
            .is_some_and(|outgoing| outgoing.candles)
    };
    assert!(view.outgoing.is_some());
    project(&mut view);
    assert!(view.flow_execution_active());
    for paint in 0..8 {
        let _ = tape_frame(&mut view, &prints, now);
        assert!(owes(&view), "paint {paint}: the replaced bubbles went");
        assert!(!view.flow_execution_replaces_history(), "paint {paint}");
    }
    let taken_over = (0..2_000).any(|_| {
        project(&mut view);
        let _ = tape_frame(&mut view, &prints, now);
        assert_ne!(owes(&view), view.flow_execution_replaces_history());
        assert!(!owes(&view) || view.flow_execution_handle().is_none());
        std::thread::sleep(std::time::Duration::from_millis(1));
        view.flow_execution_replaces_history()
    });
    assert!(taken_over);
    let flow = view.flow_execution_frame().unwrap();
    assert_eq!(flow.omitted_executions, 0);
}
