//! The native tape panned into the past: its own pipeline cut to a bounded
//! stretch of retained prints, frozen on the window's own grid, and never a
//! change to the live frame beside it.
use super::*;
use crate::projection::{
    AggressionPrimitive, DotSizing, PastTape, TapeDotFrame, TapeDotGeometry, TapeDotMemory,
    TapeDotView, TapeSource, past_block_ms,
};
use quantick_engine::{Side, Trade};

#[path = "engine_past_stable_tests.rs"]
mod stable_tests;

#[path = "engine_sealed_bubble_tests.rs"]
mod sealed_bubble_tests;

const WINDOW_MS: i64 = 30_000;
const DOT_MS: i64 = 100;

fn print(agg_id: u64, timestamp_ms: i64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

/// A deterministic, busy WIN-like tape: one print every 170 ms for five
/// minutes, prices walking a few ticks, sizes and sides varied.
fn tape() -> Vec<Trade> {
    (0..1_800_u64)
        .map(|index| {
            let step = i64::try_from(index).unwrap();
            let price = 100 + (step * 7 % 11) - (step / 97 % 5);
            let side = if step % 3 == 0 { Side::Sell } else { Side::Buy };
            print(index + 1, 1_000 + step * 170, price, 1 + step % 4, side)
        })
        .collect()
}

fn engine(trades: &[Trade]) -> BookEngine {
    engine_with(trades, true)
}

/// The native tape over `trades`: with volume dots, or tape only without.
fn engine_with(trades: &[Trade], volume_dots: bool) -> BookEngine {
    let mut engine = BookEngine::new("WINV26");
    engine.apply_visual_config(HeatmapConfig {
        show_aggressions: true,
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: false,
            show_aggressions: true,
            native_tape: volume_dots,
            tape_only: !volume_dots,
            window: crate::LaneWindow::Fixed { ms: WINDOW_MS },
            ..Default::default()
        },
        volume_dots: crate::config::VolumeDotStyle {
            enabled: volume_dots,
            ..Default::default()
        },
        ..Default::default()
    });
    for trade in trades {
        engine.record_trade(trade);
    }
    engine
}

fn latest(trades: &[Trade]) -> i64 {
    trades.last().unwrap().timestamp_ms
}

fn request(trades: &[Trade]) -> ProjectionRequest {
    let now = latest(trades);
    let mut bar = Bar::opened_by(&trades[0]);
    bar.close_time = now;
    ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: Some(bar),
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(6_000),
        lane_now_ms: Some(now),
        lane_end_cap_ms: None,
        price_range: (90.0, 115.0),
        dot_zoom: Some(DotZoom {
            native_tape: true,
            tape_window_ms: DOT_MS,
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: vec![(1_000, now)],
            tape_lead_share: 0.0,
        }),
    }
}

fn past_tape(trades: &[Trade], end_ms: i64) -> Arc<PastTape> {
    let mut engine = engine(trades);
    engine.set_tape_end(Some(end_ms));
    engine
        .project(&request(trades), SettledAge::Due)
        .expect("the tape projects");
    engine
        .published()
        .past_tape
        .expect("a past window was asked for")
}

fn sizing() -> DotSizing {
    DotSizing {
        native_tape: true,
        tape_column_px: 1.0,
        candle_column_px: 8.0,
        px_per_price: 20.0,
        typed_full: None,
    }
}

fn view(end_ms: i64, tape: &PastTape) -> TapeDotView {
    TapeDotView {
        now_ms: end_ms,
        window_ms: tape.window_ms,
        dot_window_ms: DOT_MS,
        evicted_through_ms: None,
        prices: crate::projection::PriceWindow::new(Decimal::from(90), Decimal::from(115)).unwrap(),
        geometry: TapeDotGeometry {
            left_x: 0.0,
            right_x: 1.0,
            width_px: 300.0,
            height_px: 500.0,
        },
    }
}

/// What a pane that keeps `memory` draws of `tape` held at `view`.
fn held_frame(
    memory: &mut TapeDotMemory,
    tape: &PastTape,
    view: TapeDotView,
    sizing: DotSizing,
    bubbles: &crate::BubbleStyle,
    lane: &crate::LiveLaneStyle,
) -> TapeDotFrame {
    let style = crate::config::theme::OrderflowRenderStyle::from_config(
        &HeatmapConfig::default(),
        [0, 0, 0, 255],
    );
    let source = TapeSource {
        facts: tape.projection.tape_facts.as_ref().expect("native cells"),
        overlay: None,
        style: &style,
    };
    memory.project_held(Some(source), view, sizing, bubbles, lane, &[])
}

fn frame(memory: &mut TapeDotMemory, tape: &PastTape, end_ms: i64) -> Vec<AggressionPrimitive> {
    let config = HeatmapConfig::default();
    let (bubbles, lane) = (&config.bubbles, &config.live_lane);
    held_frame(memory, tape, view(end_ms, tape), sizing(), bubbles, lane).marks
}

/// The facts a mark stands for, without its screen position or size.
fn membership(mark: &AggressionPrimitive) -> (i64, i64, Decimal, Decimal, usize) {
    (
        mark.first_timestamp_ms,
        mark.last_timestamp_ms,
        mark.price,
        mark.quantity,
        mark.trade_count,
    )
}

#[test]
fn asking_for_a_past_tape_never_changes_the_live_frame() {
    let trades = tape();
    let mut live = engine(&trades);
    let mut panned = engine(&trades);
    panned.set_tape_end(Some(latest(&trades) - 90_000));
    let input = request(&trades);
    let expected = live.project(&input, SettledAge::Due).unwrap();
    let actual = panned.project(&input, SettledAge::Due).unwrap();
    assert_eq!(*actual.projection, *expected.projection);
    assert_eq!(actual.live_edge, expected.live_edge);
    assert_eq!(actual.volume_dots, expected.volume_dots);
    assert!(
        live.published().past_tape.is_none(),
        "live asks for no past"
    );
    let past = panned.published().past_tape.expect("the past tape");
    assert_eq!(past.end_ms, latest(&trades) - 90_000);
    panned.set_tape_end(None);
    panned.project(&input, SettledAge::Due).unwrap();
    assert!(
        panned.published().past_tape.is_none(),
        "back at live the past tape is gone"
    );
}

/// Every print of the blocks the window touches, and nothing else: the
/// block-aligned stretch around the window, with exact quantities.
#[test]
fn a_past_tape_holds_exactly_the_prints_of_its_blocks() {
    let trades = tape();
    let end = latest(&trades) - 120_000;
    let past = past_tape(&trades, end);
    let block = past_block_ms(WINDOW_MS, DOT_MS);
    assert_eq!(past.block_ms, block);
    assert_eq!(past.window_ms, WINDOW_MS);
    assert_eq!(past.from_ms, (end - WINDOW_MS).div_euclid(block) * block);
    assert_eq!(past.until_ms, (end.div_euclid(block) + 1) * block);
    let expected: Decimal = trades
        .iter()
        .filter(|trade| (past.from_ms..past.until_ms).contains(&trade.timestamp_ms))
        .map(|trade| trade.quantity)
        .sum();
    let marks = &past.marks();
    assert!(marks.iter().all(|mark| mark.live));
    assert_eq!(
        marks.iter().map(|mark| mark.quantity).sum::<Decimal>(),
        expected
    );
    assert!(
        marks
            .iter()
            .all(|mark| mark.first_timestamp_ms >= past.from_ms
                && mark.last_timestamp_ms < past.until_ms)
    );
    assert_eq!(past.retained_from_ms, Some(1_000));
    assert_eq!(
        past.settled_through_ms,
        latest(&trades) - WINDOW_MS,
        "a block settles once a window has passed since its end"
    );
}

#[test]
fn the_same_data_and_window_give_the_same_past_marks() {
    let trades = tape();
    let end = latest(&trades) - 100_000;
    let (first, second) = (past_tape(&trades, end), past_tape(&trades, end));
    assert_eq!(first.projection, second.projection);
    let a = frame(&mut TapeDotMemory::default(), &first, end);
    let b = frame(&mut TapeDotMemory::default(), &second, end);
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

/// Panning moves marks and never regroups them: a mark visible at both ends
/// holds the same prints, shifted by exactly the pan — within a block and
/// across one — and a memory that panned there agrees with one that started
/// there.
#[test]
fn panning_the_past_moves_marks_without_regrouping_them() {
    let trades = tape();
    // The window starts 2 s into a block: the first pan stays inside it,
    // the second crosses into the block before.
    let block = past_block_ms(WINDOW_MS, DOT_MS);
    let start = 6 * block + 2_000;
    assert!(start < latest(&trades) - 2 * WINDOW_MS);
    for pan in [1_300, 20_000] {
        let end = start - pan;
        let (here, there) = (past_tape(&trades, start), past_tape(&trades, end));
        let mut panned = TapeDotMemory::default();
        let before = frame(&mut panned, &here, start);
        let after = frame(&mut panned, &there, end);
        let fresh = frame(&mut TapeDotMemory::default(), &there, end);
        assert_eq!(after, fresh, "frozen past: order of visits is irrelevant");
        let shift = pan as f64 / WINDOW_MS as f64;
        let mut shared = 0;
        for mark in &before {
            if let Some(moved) = after
                .iter()
                .find(|other| membership(other) == membership(mark))
            {
                shared += 1;
                assert!(
                    (moved.x - (mark.x + shift)).abs() < 1e-9,
                    "{} vs {} + {shift}",
                    moved.x,
                    mark.x
                );
            }
        }
        let overlap = before.iter().filter(|mark| mark.x + shift <= 1.0).count();
        assert_eq!(shared, overlap, "every overlapping mark kept its prints");
        assert!(shared > 10, "the fixture overlaps: {shared}");
    }
}

/// The past is bounded by the window: a stretch an hour back walks only its
/// own prints (plus a window of late-delivery grace), never the hour after it.
#[test]
fn the_past_walk_reads_its_window_and_not_the_history_after_it() {
    let mut history = LiquidityHistory::new(HeatmapConfig::default());
    for trade in tape() {
        history.record_aggression(&trade);
    }
    // A print delivered late: executed at 20_050, arriving after 60_000.
    history.record_aggression(&print(9_999, 20_050, 101, 3, Side::Buy));
    let from = 20_000;
    let reach = 30_000;
    let walked: Vec<_> = history
        .aggressions_between(from, Some(reach))
        .map(|trade| trade.timestamp_ms)
        .collect();
    assert!(walked.iter().all(|time| *time < reach + 170));
    assert!(walked.len() < 70, "{} prints walked", walked.len());
    assert!(
        !walked.contains(&20_050),
        "delivered after the tape passed `reach`"
    );
    assert!(
        history
            .aggressions_between(from, None)
            .any(|trade| trade.timestamp_ms == 20_050),
        "without a reach the walk runs to the newest delivery"
    );
}

#[test]
fn retention_is_reported_where_the_first_complete_print_is() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        max_aggressions: 100,
        ..Default::default()
    });
    assert_eq!(history.tape_retained_from_ms(), None);
    for trade in tape().into_iter().take(300) {
        history.record_aggression(&trade);
    }
    let evicted = history
        .evicted_through_ms()
        .expect("the cap evicted prints");
    assert_eq!(history.tape_retained_from_ms(), Some(evicted + 1));
    let fresh = {
        let mut history = LiquidityHistory::new(HeatmapConfig::default());
        history.record_aggression(&tape()[3]);
        history.tape_retained_from_ms()
    };
    assert_eq!(fresh, Some(tape()[3].timestamp_ms));
}

/// A settled stretch is read once: a drag inside the same blocks reuses its
/// facts and only moves the end, and crossing a block reads the new stretch.
#[test]
fn a_drag_inside_settled_blocks_rereads_no_history() {
    let trades = tape();
    let mut engine = engine(&trades);
    let block = past_block_ms(WINDOW_MS, DOT_MS);
    let first = 6 * block + 2_000;
    let input = request(&trades);
    let mut past_at = |end_ms: i64| {
        engine.set_tape_end(Some(end_ms));
        engine.project(&input, SettledAge::Due).unwrap();
        engine.published().past_tape.unwrap()
    };
    let (a, b, c) = (
        past_at(first),
        past_at(first - 1_000),
        past_at(first - 3_000),
    );
    assert!(
        Arc::ptr_eq(&a.projection, &b.projection),
        "same blocks, same facts"
    );
    assert_eq!(b.end_ms, first - 1_000);
    assert!(
        !Arc::ptr_eq(&b.projection, &c.projection),
        "a new block is read"
    );
    assert_eq!(*c, *past_tape(&trades, first - 3_000));
}

/// A frozen block draws only while its prints are retained. Eviction moves
/// the retained tape's start forward, and a block frozen before it would
/// keep drawing evicted prints left of "no tape retained before"; what is
/// left is the same groups without them.
#[test]
fn a_frozen_block_leaves_the_past_once_its_prints_are_evicted() {
    let trades = tape();
    let end = latest(&trades) - 100_000;
    let past = past_tape(&trades, end);
    let mut memory = TapeDotMemory::default();
    let before = frame(&mut memory, &past, end);
    assert!(memory.sealed_chunk_count() > 0, "the fixture sealed chunks");
    let retained_from = (end - WINDOW_MS / 2).div_euclid(DOT_MS) * DOT_MS;
    assert!(
        before
            .iter()
            .any(|mark| mark.first_timestamp_ms < retained_from)
    );
    let mut projection = (*past.projection).clone();
    projection.tape_facts = Some(Arc::new(past.facts_from(retained_from)));
    let evicted = PastTape {
        retained_from_ms: Some(retained_from),
        projection: Arc::new(projection),
        ..(*past).clone()
    };
    let at = TapeDotView {
        evicted_through_ms: Some(retained_from - 1),
        ..view(end, &evicted)
    };
    let config = HeatmapConfig::default();
    let (bubbles, lane) = (&config.bubbles, &config.live_lane);
    let after = held_frame(&mut memory, &evicted, at, sizing(), bubbles, lane).marks;
    assert!(
        after
            .iter()
            .all(|mark| mark.first_timestamp_ms >= retained_from),
        "no evicted print is drawn"
    );
    let first = trades
        .iter()
        .find(|trade| trade.timestamp_ms >= retained_from)
        .expect("a print is retained");
    let mut left: Vec<Vec<u64>> = (before.iter())
        .map(|mark| {
            let ids = mark.agg_ids.iter().copied();
            ids.filter(|id| *id >= first.agg_id).collect()
        })
        .filter(|ids: &Vec<u64>| !ids.is_empty())
        .collect();
    let mut kept: Vec<_> = after.iter().map(|mark| mark.agg_ids.clone()).collect();
    left.sort();
    kept.sort();
    assert!(!kept.is_empty());
    assert_eq!(kept, left, "eviction regroups nothing it leaves");
}

/// A print delivered long after it executed is read by a fold whose walk
/// reaches it and not by one whose walk stops before it: a pan that moves
/// the walk's reach folds that print's window again rather than copy it.
#[test]
fn a_pan_that_moves_the_walk_folds_a_late_print_it_now_reaches() {
    let mut trades = tape();
    // Executed at 250_050, delivered after the newest print.
    trades.push(print(9_999, 250_050, 101, 3, Side::Buy));
    let mut engine = engine(&trades);
    let ask = request(&trades);
    for end_ms in [265_000, 275_000] {
        engine.set_tape_end(Some(end_ms));
        engine.project(&ask, SettledAge::Due).expect("a frame");
    }
    let published = engine.published();
    assert_eq!(
        published.rebuilds.held_tape_continued, 1,
        "the pan continues the hold's fold"
    );
    let continued = published.past_tape.expect("held");
    assert_eq!(
        *continued,
        *past_tape(&trades, 275_000),
        "a continued held tape is the tape a fresh fold draws"
    );
}

/// Tape only without volume dots: the held tape draws the marks the live
/// tape drew for the same prints when its edge stood at the held end, in the
/// same places on the same rows.
#[test]
fn a_held_tape_without_volume_dots_draws_the_live_tapes_marks() {
    let trades = tape();
    let end = latest(&trades) - 120_000;
    let mut held = engine_with(&trades, false);
    held.set_tape_end(Some(end));
    held.project(&request(&trades), SettledAge::Due).unwrap();
    let past = held.published().past_tape.expect("the past tape");
    let shown = &past.projection.aggressions;

    let before: Vec<_> = trades
        .iter()
        .filter(|trade| trade.timestamp_ms <= end)
        .cloned()
        .collect();
    let mut live = engine_with(&before, false);
    let mut at_end = request(&trades);
    at_end.lane_now_ms = Some(end);
    let frame = live.project(&at_end, SettledAge::Due).unwrap();
    let drawn: Vec<_> = frame
        .projection
        .aggressions
        .iter()
        .filter(|mark| mark.live)
        .collect();

    assert!(drawn.len() > 10, "the live tape drew {}", drawn.len());
    assert_eq!(shown.len(), drawn.len());
    for (held, live) in shown.iter().zip(drawn) {
        assert_eq!(membership(held), membership(live));
        assert!((held.x - live.x).abs() < 1e-9, "{} vs {}", held.x, live.x);
        assert!((held.y - live.y).abs() < 1e-9, "{} vs {}", held.y, live.y);
    }
    assert_eq!(past.projection.price_window, frame.projection.price_window);
    assert!(past.price_range().is_some(), "its prints fit the axis");
}

/// Without volume dots a held tape's marks sit on the lane ending at the
/// held end: an end moved inside the same block places them again, as a
/// hold made there first does.
#[test]
fn a_held_tape_without_volume_dots_moves_its_marks_with_the_held_end() {
    let trades = tape();
    let end = latest(&trades) - 120_000;
    let held_at = |engine: &mut BookEngine, end_ms: i64| {
        engine.set_tape_end(Some(end_ms));
        engine.project(&request(&trades), SettledAge::Due).unwrap();
        engine.published().past_tape.expect("the past tape")
    };
    let mut moved = engine_with(&trades, false);
    let before = held_at(&mut moved, end);
    let after = held_at(&mut moved, end - 1_000);
    assert_eq!(before.from_ms, after.from_ms, "the same block");
    let fresh = held_at(&mut engine_with(&trades, false), end - 1_000);
    assert_eq!(after.projection, fresh.projection);
    assert_ne!(after.projection, before.projection);

    // Until the worker answers, the marks at hand stand where it will put them.
    let slots = request(&trades).closed.len() + 2;
    let start = 1.0 - 1.0 / slots as f64;
    let carried =
        crate::projection::held_marks_at(&before.projection, end - 1_000, WINDOW_MS, start);
    let mut met = 0;
    for mark in &carried.aggressions {
        assert!((start..=1.0).contains(&mark.x), "off the tape: {}", mark.x);
        let same = |other: &&AggressionPrimitive| membership(other) == membership(mark);
        if let Some(folded) = after.projection.aggressions.iter().find(same) {
            met += 1;
            assert!(
                (folded.x - mark.x).abs() < 1e-5,
                "{} vs {}",
                folded.x,
                mark.x
            );
            assert_eq!(folded.y, mark.y);
        }
    }
    assert!(met > 10, "{met} marks met");
}

/// The engine alone keeps a held tape on screen: a setting its marks do not
/// answer to or a rewritten history leaves the tape drawn published until the
/// next fold replaces it, even past a request that draws none. Live drops it.
#[test]
fn a_held_tape_stays_published_until_another_replaces_it() {
    let trades = tape();
    let end_ms = latest(&trades) - 90_000;
    let mut laneless = request(&trades);
    laneless.lane = false;
    type Change = fn(&mut BookEngine);
    let rows: [(&str, Change); 2] = [
        ("a setting", |engine| {
            let mut config = engine.config.clone();
            config.live_lane.fold_market_closed ^= true;
            engine.apply_visual_config(config);
        }),
        ("a rewritten history", |engine| {
            let next = engine.history.epoch();
            let history = std::mem::replace(
                &mut engine.history,
                LiquidityHistory::new(HeatmapConfig::default()),
            );
            engine.history = history.succeeding(next);
        }),
    ];
    for (row, change) in rows {
        let mut engine = engine(&trades);
        engine.set_tape_end(Some(end_ms));
        engine.project(&request(&trades), SettledAge::Due);
        let drawn = engine.published().past_tape.expect("held");
        change(&mut engine);
        let shows_it = |engine: &BookEngine| {
            let past = engine.published().past_tape;
            past.is_some_and(|past| Arc::ptr_eq(&past, &drawn))
        };
        assert!(shows_it(&engine), "{row}: published before the next fold");
        engine.project(&laneless, SettledAge::Due);
        assert!(
            shows_it(&engine),
            "{row}: published past a request without it"
        );
        engine.project(&request(&trades), SettledAge::Due);
        let next = engine.published().past_tape.expect("folded again");
        assert!(!Arc::ptr_eq(&next, &drawn), "{row}: never reused as whole");
        engine.set_tape_end(None);
        assert!(
            engine.published().past_tape.is_none(),
            "{row}: live drops it"
        );
    }
}

/// A setting the marks answer to, and a new symbol, drop the tape folded
/// before them at once: no pass, however short, publishes its marks again.
#[test]
fn a_regroup_or_a_new_symbol_drops_the_held_tape() {
    let trades = tape();
    let end_ms = latest(&trades) - 90_000;
    let held = || {
        let mut engine = engine(&trades);
        engine.set_tape_end(Some(end_ms));
        engine.project(&request(&trades), SettledAge::Due);
        engine
    };
    let mut regrouped = held();
    let mut config = regrouped.config.clone();
    config.bubbles.min_quantity = 4.0;
    regrouped.apply_visual_config(config.clone());
    assert!(regrouped.published().past_tape.is_none(), "a regroup");
    let mut fresh = engine(&trades);
    fresh.apply_visual_config(config);
    fresh.set_tape_end(Some(end_ms));
    for engine in [&mut regrouped, &mut fresh] {
        engine.project(&request(&trades), SettledAge::Due);
    }
    assert!(fresh.published().past_tape.is_some());
    assert_eq!(regrouped.published().past_tape, fresh.published().past_tape);

    let mut moved = held();
    moved.reset_for_symbol("WDOF26");
    assert!(moved.published().past_tape.is_none(), "a new symbol");
}
