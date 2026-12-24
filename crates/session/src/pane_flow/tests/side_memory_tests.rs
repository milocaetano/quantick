//! What each half of the pane keeps, and which frame it learns from.
use super::super::*;
use super::pane_on;
use crate::pane_flow::sides::{alike, learned};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_orderflow::engine::ProjectionRequest;
use quantick_orderflow::kept_screen::PaintAsk;
use quantick_orderflow::projection::{HeatmapProjection, PaneGeometry};
use quantick_orderflow::{DisplayGrouping, EffectiveGrouping};
use std::sync::Arc;

type Frame = Arc<VisibleOrderflow>;

fn frame(opens: &[i64]) -> Frame {
    let grouping =
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100));
    let projection = Arc::new(HeatmapProjection::empty(true, grouping));
    Arc::new(VisibleOrderflow {
        opens: opens.into(),
        ..VisibleOrderflow::fixture(projection, opens.len())
    })
}

const BARS: [i64; 3] = [0, 1_000, 2_000];

/// One paint of the pane's memories with `[trail, tape]` shown.
fn open(
    pane: &mut OrderflowPane<TestThreads>,
    shown: [bool; 2],
    alike: bool,
) -> [Option<Frame>; 2] {
    let ask = PaintAsk {
        first_slot: 0,
        opens: BARS,
        bucket: Decimal::ONE,
        axis: (0.0, 1.0),
    };
    pane.open_sides(ask, shown, alike)
}

fn request(price_range: (f64, f64)) -> ProjectionRequest {
    ProjectionRequest {
        timeline_revision: 1,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: None,
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(15_000),
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range,
        dot_zoom: None,
    }
}

/// With the candles hidden, their memory goes on learning from the tape's
/// frame only while both halves would ask for the same thing: a tape on its
/// own rows is not the candles' picture.
#[test]
fn the_hidden_candles_learn_from_the_tape_only_while_both_ask_alike() {
    let asks = [request((90.0, 210.0)), request((0.0, 1_000.0))];
    for (asked, learns) in [([&asks[0], &asks[0]], true), ([&asks[1], &asks[0]], false)] {
        let mut pane = pane_on("WINV26");
        let seen = frame(&BARS);
        pane.published.frame = Some(Arc::clone(&seen));
        open(&mut pane, [true, true], true);
        let tape = frame(&BARS);
        pane.published.frame = Some(Arc::clone(&tape));
        let [_, own] = open(&mut pane, [false, true], alike(asked));
        let newest = pane.kept.newest().expect("the candles keep a frame");
        assert_eq!(Arc::ptr_eq(newest, &tape), learns);
        assert_eq!(Arc::ptr_eq(newest, &seen), !learns);
        // Either way the tape is painted from its own.
        assert!(learns || own.is_some_and(|own| Arc::ptr_eq(&own, &tape)));
    }
    let published = BookPublished {
        frame: Some(frame(&BARS)),
        ..BookPublished::initial()
    };
    let hidden = |side, alike| learned(&published, side, false, alike).is_some();
    for side in [LaneSide::Trail, LaneSide::Tape] {
        assert!(hidden(side, true) && !hidden(side, false), "{side:?}");
    }
}

/// While the worker owes both halves a frame, each stands in with its own.
#[test]
fn each_half_stands_in_with_its_own_frame_and_another_market_drops_both() {
    let mut pane = pane_on("WINV26");
    let (trail, tape) = (frame(&BARS), frame(&BARS[1..]));
    pane.published.trail_frame = Some(trail);
    pane.published.frame = Some(tape);
    let slots = |shown: [Option<Frame>; 2]| shown.map(|shown| shown.map(|shown| shown.slot_count));
    let both = slots(open(&mut pane, [true, true], false));
    assert_eq!(both, [Some(3), Some(2)]);
    pane.published.frame = None;
    pane.published.trail_frame = None;
    let owed = slots(open(&mut pane, [true, true], false));
    assert_eq!(owed, both, "each its own while owed");
    pane.reset_for_symbol("WDOV26");
    let gone = slots(open(&mut pane, [true, true], false));
    assert_eq!(gone, [None, None], "another market keeps neither");
}

/// The tape a change of look replaces is the tape's frame, and the candles'
/// bubbles FLOW still owes come from the candles'.
#[test]
fn a_replaced_look_keeps_a_frame_a_side() {
    let mut pane = pane_on("WINV26");
    let (trail, tape) = (frame(&BARS), frame(&BARS));
    pane.published.trail_frame = Some(Arc::clone(&trail));
    pane.published.frame = Some(Arc::clone(&tape));
    let config = pane.config.clone();
    let style = quantick_orderflow::config::theme::OrderflowRenderStyle::from_config(
        &config,
        [0, 0, 0, 255],
    );
    *pane.tape_style.get_mut() = Some(style);
    pane.restart_tape(&config);
    let outgoing = pane.shown_outgoing().expect("the old look");
    assert!(Arc::ptr_eq(&outgoing.tape.frame, &tape));
    let candles = pane.outgoing_candles().expect("the old look");
    assert!(Arc::ptr_eq(&candles.tape.frame, &trail));
}

/// The pane asks the worker once per side shown at every paint, whichever
/// halves show and whether or not they have a frame each.
#[test]
fn every_paint_asks_once_for_each_side_shown() {
    let mut pane = pane_on("WINV26");
    let trade = Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::from(150),
        quantity: Decimal::from(5),
        side: quantick_engine::Side::Buy,
    };
    pane.record_trade(&trade);
    let bar = Bar::opened_by(&trade);
    // Each side draws a layer of its own, so neither view asks for nothing.
    pane.edit_config(|config| config.show_aggressions = true);
    for (view, sides) in [
        (LaneView::Beside, [true, true]),
        (LaneView::TapeOnly, [false, true]),
        (LaneView::CandlesOnly, [true, false]),
    ] {
        pane.set_lane_view(view);
        let (worker, commands) = BookWorker::recording_for_test();
        pane.worker = worker;
        for paint in 0..3 {
            pane.project_visible(
                VisibleBarTimeline::new(1, 0, &[], Some(&bar)),
                view != LaneView::CandlesOnly,
                true,
                Some(15_000),
                (90.0, 210.0),
                None::<PaneGeometry>,
                &mut (),
            );
            let asked: Vec<_> = (commands.try_iter())
                .filter_map(|command| match command {
                    BookCommand::Project(asked) => {
                        Some([asked.trail.is_some(), asked.tape.is_some()])
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(asked, [sides], "{view:?}, paint {paint}");
        }
    }
}
