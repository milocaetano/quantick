//! The two halves painted from a frame each: every half is what the single
//! pass draws there from that half's own frame.
use super::super::*;
use super::pane_on;
use quantick_appearance::scene::{ScenePrim, testkit::FixedMeasure};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::flow_geometry::{FlowRect, ProjectedLayout};
use quantick_chart::indicator_scene::SceneLayer;
use quantick_chart::viewport::Viewport;
use quantick_engine::Side;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{ProjectionRequest, SideRequests};
use quantick_orderflow::projection::PaneGeometry;
use quantick_orderflow::tape_view::TapeEnd;
use std::sync::Arc;

type Pane = OrderflowPane<TestThreads>;
type Frame = Arc<VisibleOrderflow>;

const CHART: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 1_000.0,
    bottom: 400.0,
};
const LANE_PX: f32 = 400.0;
const DIVIDER: f32 = 600.0;
const STRIP_PX: f32 = 40.0;
const AXIS: (f64, f64) = (90.0, 111.0);
const BAR_MS: i64 = 2_000;

/// A pane and the bars of the prints it recorded.
struct Recorded {
    pane: Pane,
    bars: Vec<Bar>,
    now_ms: i64,
    step: i64,
}

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

/// Thirty seconds of book and prints: on the native tape of `dots`, or in
/// print bubbles on the ordinary lane.
fn recorded(dots: bool) -> Recorded {
    let mut pane = pane_on("WINV26");
    let before = pane.config.clone();
    if dots {
        assert!(pane.apply_preset("mini index regions"));
        pane.config.live_lane.tape_only = false;
        pane.config.live_lane.native_tape = true;
    } else {
        pane.config = HeatmapConfig::default();
    }
    pane.config.show_depth = true;
    pane.config.show_aggressions = true;
    pane.config.live_lane.enabled = true;
    pane.config.live_lane.show_depth = true;
    pane.config.live_lane.show_aggressions = true;
    pane.config.live_lane.forward_book_preview = true;
    pane.config.price_grouping = Decimal::ONE;
    pane.commit_config_changes(before);
    pane.set_live_lane_window(LaneWindow::Fixed { ms: 10_000 });
    pane.set_enabled(true, 1);
    pane.set_slice_marks(STRIP_PX, 0);
    let side = |prices: std::ops::Range<i64>| prices.map(|at| level(at, 5 + at % 7)).collect();
    pane.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: 1,
        observed_at_ms: 1_000,
        effective_at_ms: 1_000,
        price_step: None,
        snapshot: BookSnapshot::new(10, side(80..101), side(101..121), BookCoverage::Full),
    });
    let mut recorded = Recorded {
        pane,
        bars: vec![],
        now_ms: 1_000,
        step: 0,
    };
    for _ in 0..60 {
        recorded.advance();
    }
    recorded
}

impl Recorded {
    /// Half a second more of both books and one print.
    fn advance(&mut self) {
        self.now_ms += 500;
        self.step += 1;
        let (step, now) = (self.step, self.now_ms);
        let update = 10 + u64::try_from(step).unwrap();
        self.pane.handle_depth_event(DepthEvent::Update {
            symbol: "WINV26".to_owned(),
            generation: 1,
            event_time_ms: now,
            delta: BookDelta::new(
                update,
                update,
                vec![level(100 - step % 5, 3 + step * 13 % 60)],
                vec![level(101 + step % 4, 3 + step * 17 % 60)],
            ),
        });
        let trade = Trade {
            agg_id: u64::try_from(step).unwrap(),
            timestamp_ms: now,
            price: Decimal::from(99 + step % 4),
            quantity: Decimal::from(1 + step % 9),
            side: if step % 3 == 0 { Side::Sell } else { Side::Buy },
        };
        self.pane.record_trade(&trade);
        match self.bars.last_mut() {
            Some(bar) if now - bar.open_time < BAR_MS => bar.extend(&trade),
            _ => self.bars.push(Bar::opened_by(&trade)),
        }
    }

    fn geometry(&self, height_px: f32) -> PaneGeometry {
        PaneGeometry {
            px_per_bar: 40.0,
            lane_width_px: LANE_PX,
            lane_window_ms: 10_000,
            height_px,
            lane_bars: (self.bars.iter())
                .map(|bar| (bar.open_time, bar.close_time))
                .collect(),
        }
    }

    /// One paint's ask, and the frame it answers once there is one.
    fn ask(&mut self) -> Option<Frame> {
        let lane = self.pane.config.live_lane.shown_view() != LaneView::CandlesOnly;
        let (now, geometry) = (self.now_ms, self.geometry(CHART.height()));
        self.pane.set_replay_clock_at(now, Some(now), None);
        let (partial, closed) = self.bars.split_last().unwrap();
        let timeline = VisibleBarTimeline::new(1, 0, closed, Some(partial));
        let reference = Some(BAR_MS);
        (self.pane).project_visible(
            timeline,
            lane,
            true,
            reference,
            AXIS,
            Some(geometry),
            &mut (),
        )
    }

    fn project(&mut self) -> Frame {
        self.ask().expect("a frame")
    }

    /// [`Self::project`], once the worker answered all it was sent.
    fn settled(&mut self) -> Frame {
        for _ in 0..2 {
            self.ask();
            self.pane.flush_for_test();
        }
        self.project()
    }

    /// What a side asks for over `price_range` on a pane `height_px` tall.
    fn request(&mut self, price_range: (f64, f64), height_px: f32) -> ProjectionRequest {
        let geometry = self.geometry(height_px);
        let config = self.pane.config.clone();
        let mut rungs = quantick_orderflow::DotRungMemory::default();
        let (partial, closed) = self.bars.split_last().unwrap();
        ProjectionRequest {
            timeline_revision: 1,
            first_bar_index: 0,
            zoom_slots: 0,
            closed: closed.to_vec(),
            partial: Some(partial.clone()),
            lane: true,
            on_newest_bar: true,
            lane_reference_ms: Some(BAR_MS),
            lane_now_ms: self.pane.lane_now_ms(),
            lane_end_cap_ms: None,
            price_range,
            dot_zoom: Some(rungs.choose(geometry, &config, price_range, None)),
        }
    }

    /// Both passes over `frame`, in paint order, with a lane `lane_px` wide.
    fn paint_lane(&self, frame: &Frame, lane_px: f32) -> [Vec<SceneLayer>; 2] {
        let viewport = &mut Viewport::new();
        viewport.set_px_per_bar(40.0);
        let (first, slots) = (frame.first_bar_index, frame.slot_count);
        let mut layout =
            ProjectedLayout::new(CHART, viewport, self.bars.len(), first, slots, lane_px);
        layout.trail_strip_px = if lane_px < CHART.width() {
            STRIP_PX
        } else {
            0.0
        };
        let style = OrderflowRenderStyle::from_config(&self.pane.config, [9, 9, 9, 255]);
        let (look, on) = ((layout, style), (AXIS, true));
        let screen = (Some([DIVIDER + 60.0, 200.0]), 1.0);
        let depth = (self.pane).depth_layers(frame, look.clone(), on, screen, &mut ());
        [
            depth,
            self.pane.bubble_layers(frame, look, on, &FixedMeasure, "+"),
        ]
    }

    /// Both passes over `frame`, in paint order, with both halves shown.
    fn paint(&self, frame: &Frame) -> [Vec<SceneLayer>; 2] {
        self.paint_lane(frame, LANE_PX)
    }

    /// Paint `frame` and leave what the passes step once a paint as it was.
    fn paint_aside(&mut self, frame: &Frame, steps: &mut Steps) -> [Vec<SceneLayer>; 2] {
        steps.swap(&mut self.pane);
        let own = self.pane.tape_frame.take();
        let painted = self.paint(frame);
        self.pane.tape_frame = own;
        steps.swap(&mut self.pane);
        painted
    }
}

/// What a paint steps once: a second set of them paints the same frames
/// another way without moving the pane's.
#[derive(Default)]
struct Steps {
    bbo: quantick_chart::flow_scene::bbo_lines::BboFade,
    strip: quantick_chart::flow_scene::strip_glide::StripGlide,
    depth_only: quantick_chart::flow_scene::liquidity_events::DepthOnlyZoom,
}

impl Steps {
    fn swap(&mut self, pane: &mut Pane) {
        std::mem::swap(&mut self.bbo, &mut pane.bbo_fade);
        std::mem::swap(&mut self.strip, &mut pane.strip_glide);
        std::mem::swap(&mut self.depth_only, &mut pane.depth_only_zoom);
    }
}

/// What shows of `layers` on one half, in paint order: each mark under the
/// clip it keeps there, a mesh as its quads that reach it.
fn half(layers: &[SceneLayer], side: LaneSide) -> Vec<(FlowRect, ScenePrim)> {
    let half = match side {
        LaneSide::Trail => CHART.with_right(DIVIDER),
        LaneSide::Tape => FlowRect {
            left: DIVIDER,
            ..CHART
        },
    };
    let mut shown = vec![];
    for layer in layers {
        let clip = layer.clip.map_or(half, |clip| clip.intersect(half));
        if !clip.is_positive() {
            continue;
        }
        for prim in &layer.prims {
            let mut prim = prim.clone();
            if let ScenePrim::Quads(quads) = &mut prim {
                (quads.0).retain(|quad| quad.rect[0] < clip.right && quad.rect[2] > clip.left);
                if quads.0.is_empty() {
                    continue;
                }
            }
            shown.push((clip, prim));
        }
    }
    shown
}

/// Each half of `split` is that half of the single pass over its own frame.
#[track_caller]
fn assert_halves(
    split: &[Vec<SceneLayer>; 2],
    [trail, tape]: [&[Vec<SceneLayer>; 2]; 2],
    why: &str,
) {
    for (pass, name) in ["depth", "bubbles"].into_iter().enumerate() {
        for (side, own) in [(LaneSide::Trail, trail), (LaneSide::Tape, tape)] {
            let (got, want) = (half(&split[pass], side), half(&own[pass], side));
            assert_eq!(got.len(), want.len(), "{why}: {name}, {side:?}");
            for (at, (got, want)) in got.iter().zip(&want).enumerate() {
                assert!(
                    got == want,
                    "{why}: {name}, {side:?}, mark {at}:\n{got:?}\n{want:?}"
                );
            }
        }
    }
}

/// How many heat quads a depth pass leaves on each half.
fn heat([depth, _]: &[Vec<SceneLayer>; 2]) -> [usize; 2] {
    [LaneSide::Trail, LaneSide::Tape].map(|side| {
        let quads = half(depth, side).into_iter().map(|(_, prim)| match prim {
            ScenePrim::Quads(quads) => quads.0.len(),
            _ => 0,
        });
        quads.sum()
    })
}

/// Another frame of the same content: the halves then stand apart.
fn copy(frame: &Frame) -> Frame {
    Arc::new(VisibleOrderflow::clone(frame))
}

/// Painted in halves from two equal frames, the pane is the pane painted at
/// once, paint after paint: live, through a book update and a bar that opens,
/// across the zoom that hides the best bid and ask, held and dragged.
#[test]
fn two_equal_frames_paint_what_one_does() {
    for dots in [true, false] {
        let mut of = recorded(dots);
        let mut steps = Steps::default();
        let mut check = |of: &mut Recorded, frame: Frame, why: &str| {
            let once = of.paint_aside(&frame, &mut steps);
            of.pane.tape_frame = Some(copy(&frame));
            let split = of.paint(&frame);
            assert_halves(&split, [&once, &once], &format!("dots {dots}, {why}"));
            let [trail, tape] = heat(&split);
            assert!(trail > 0 && tape > 0, "{why}: {trail} and {tape} quads");
        };
        for _ in 0..3 {
            let frame = of.settled();
            check(&mut of, frame, "settled");
        }
        for _ in 0..5 {
            of.advance();
            let frame = of.project();
            check(&mut of, frame, "a print and a book the worker owes");
        }
        of.now_ms += 60_000;
        let frame = of.settled();
        check(&mut of, frame, "quiet");
        of.now_ms -= 60_000;
        for ms in [900_000, 10_000] {
            (of.pane).set_live_lane_window(LaneWindow::Fixed { ms });
            for _ in 0..4 {
                let frame = of.settled();
                check(&mut of, frame, "zoomed");
            }
        }
        let end_ms = of.now_ms - 12_000;
        of.pane.set_tape_end(TapeEnd::Past { end_ms });
        for _ in 0..6 {
            let frame = of.settled();
            check(&mut of, frame, "held");
        }
        for _ in 0..4 {
            of.pane.pan_tape(25.0, LANE_PX);
            let frame = of.project();
            check(&mut of, frame, "dragged");
        }
    }
}

/// Tape alone and trail alone each paint the exact same primitives as the
/// single pass over that side's own frame, even after the two sides held
/// distinct frames.
#[test]
fn tape_alone_and_trail_alone_paint_what_their_own_frame_does() {
    let near = (95.0, 106.0);
    for (view, lane_px, side) in [
        (LaneView::TapeOnly, CHART.width(), LaneSide::Tape),
        (LaneView::CandlesOnly, 0.0, LaneSide::Trail),
    ] {
        let mut of = recorded(true);
        of.settled();
        let asked = SideRequests {
            trail: Some(of.request(AXIS, CHART.height())),
            tape: Some(of.request(near, CHART.height() / 2.0)),
        };
        of.pane.worker.send(BookCommand::Project(Box::new(asked)));
        of.pane.flush_for_test();
        let expected = Arc::clone(of.pane.published().frame_of(side).expect("own frame"));
        let mut steps = Steps::default();

        assert!(of.pane.set_lane_view(view));
        let shown = of.project();
        let single = {
            steps.swap(&mut of.pane);
            let own = of.pane.tape_frame.take();
            let painted = of.paint_lane(&expected, lane_px);
            of.pane.tape_frame = own;
            steps.swap(&mut of.pane);
            painted
        };
        let split = of.paint_lane(&shown, lane_px);
        for (pass, name) in ["depth", "bubbles"].into_iter().enumerate() {
            assert_eq!(
                split[pass].len(),
                single[pass].len(),
                "{view:?}: {name} layer count"
            );
            for (at, (got, want)) in split[pass].iter().zip(&single[pass]).enumerate() {
                assert_eq!(got.clip, want.clip, "{view:?}: {name} layer {at} clip");
                assert_eq!(got.prims, want.prims, "{view:?}: {name} layer {at} prims");
            }
        }
        let total_quads: usize = split[0]
            .iter()
            .flat_map(|layer| &layer.prims)
            .map(|prim| match prim {
                ScenePrim::Quads(quads) => quads.0.len(),
                _ => 0,
            })
            .sum();
        assert!(total_quads > 0, "{view:?}: painted heat quads");
    }
}

/// Frames of a different height, of a different price range, and of both:
/// each half is painted whole from its own.
#[test]
fn a_half_is_its_own_frames_whatever_the_other_was_built_for() {
    let near = (95.0, 106.0);
    let tall = CHART.height();
    for dots in [true, false] {
        for (why, range, height) in [
            ("height", AXIS, tall / 2.0),
            ("price range", near, tall),
            ("height and price range", near, tall / 2.0),
        ] {
            let mut of = recorded(dots);
            of.settled();
            for swapped in [false, true] {
                let mut asks = [of.request(range, height), of.request(AXIS, tall)];
                if swapped {
                    asks.reverse();
                }
                let [trail, tape] = asks;
                assert_ne!(trail, tape, "{why}");
                let asked = SideRequests {
                    trail: Some(trail),
                    tape: Some(tape),
                };
                of.pane.worker.send(BookCommand::Project(Box::new(asked)));
                of.pane.flush_for_test();
                let own = |side| Arc::clone(of.pane.published().frame_of(side).unwrap());
                let [trail, tape] = [LaneSide::Trail, LaneSide::Tape].map(own);
                assert!(!Arc::ptr_eq(&trail, &tape), "{why}: a frame each");
                let whole =
                    [&trail, &tape].map(|frame| of.paint_aside(frame, &mut Steps::default()));
                of.pane.tape_frame = Some(tape);
                Steps::default().swap(&mut of.pane);
                let split = of.paint(&trail);
                let why = format!("dots {dots}, {why}, swapped {swapped}");
                assert_halves(&split, [&whole[0], &whole[1]], &why);
                let [candles, lane] = heat(&split);
                assert!(candles > 0 && lane > 0, "{why}: {candles}, {lane} quads");
            }
        }
    }
}

/// One half's frame bars behind the other's, and then not there yet: neither
/// half is ever left without its heat.
#[test]
fn no_half_blanks_while_its_frame_is_older_or_owed() {
    let mut of = recorded(true);
    let older = of.settled();
    for _ in 0..6 {
        of.advance();
    }
    let newer = of.settled();
    assert_ne!(older.slot_count, newer.slot_count, "bars opened since");
    for (why, trail, tape) in [
        ("the tape's older", &newer, &older),
        ("the trail's older", &older, &newer),
    ] {
        let whole = [trail, tape].map(|frame| of.paint_aside(frame, &mut Steps::default()));
        Steps::default().swap(&mut of.pane);
        of.pane.tape_frame = Some(copy(tape));
        let split = of.paint(trail);
        assert_halves(&split, [&whole[0], &whole[1]], why);
        let [candles, lane] = heat(&split);
        assert!(candles > 0 && lane > 0, "{why}: {candles}, {lane} quads");
    }
    // Owed: the worker forgets both, and each half stands in with its own.
    let mut apart = of.request((95.0, 106.0), 200.0);
    apart.timeline_revision = 2;
    let asked = SideRequests {
        trail: Some(of.request(AXIS, CHART.height())),
        tape: Some(apart),
    };
    of.pane.worker.send(BookCommand::Project(Box::new(asked)));
    of.pane.flush_for_test();
    let frame = of.project();
    assert!(of.pane.tape_frame.is_some(), "a frame each");
    let before = heat(&of.paint(&frame));
    let config = of.pane.config.clone();
    of.pane.restart_tape(&config);
    let frame = of.project();
    let owed = heat(&of.paint(&frame));
    assert!(
        before.iter().chain(&owed).all(|quads| *quads > 0),
        "{before:?}, {owed:?}"
    );
}

/// The cursor reads the frame painted under it.
#[test]
fn the_cursor_reads_the_half_it_is_over() {
    let mut of = recorded(true);
    let trail = of.settled();
    let tape = copy(&trail);
    let at = |pane: &Pane, x| Arc::clone(pane.drawn_frame_at(x, DIVIDER).unwrap());
    let shared = at(&of.pane, DIVIDER - 1.0);
    assert!(Arc::ptr_eq(&at(&of.pane, DIVIDER), &shared), "one for both");
    of.pane.tape_frame = Some(Arc::clone(&tape));
    assert!(Arc::ptr_eq(&at(&of.pane, DIVIDER), &tape));
    assert!(Arc::ptr_eq(&at(&of.pane, DIVIDER - 1.0), &shared));
}

#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn full_book_paint_cost() {
    use std::hint::black_box;
    use std::time::Instant;

    let mut pane = pane_on("WINV26");
    let before = pane.config.clone();
    assert!(pane.apply_preset("mini index regions"));
    pane.config.live_lane.tape_only = false;
    pane.config.live_lane.native_tape = true;
    pane.config.show_depth = true;
    pane.config.show_aggressions = true;
    pane.config.live_lane.enabled = true;
    pane.config.live_lane.show_depth = true;
    pane.config.live_lane.show_aggressions = true;
    pane.config.live_lane.forward_book_preview = true;
    pane.config.price_grouping = Decimal::from(2);
    pane.commit_config_changes(before);
    pane.set_live_lane_window(LaneWindow::Fixed { ms: 15_000 });
    pane.set_enabled(true, 1);
    pane.set_slice_marks(STRIP_PX, 0);
    let mid = 130_000_i64;
    let tick = 5_i64;
    let bids: Vec<_> = (0..700_i64)
        .map(|i| level(mid - (i + 1) * tick, 5 + i % 19))
        .collect();
    let asks: Vec<_> = (0..960_i64)
        .map(|i| level(mid + i * tick, 5 + i % 23))
        .collect();
    pane.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: 1,
        observed_at_ms: 1_000,
        effective_at_ms: 1_000,
        price_step: Some(Decimal::from(tick)),
        snapshot: BookSnapshot::new(10, bids, asks, BookCoverage::Full),
    });
    let mut of = Recorded {
        pane,
        bars: vec![],
        now_ms: 1_000,
        step: 0,
    };
    for _ in 0..300 {
        of.now_ms += 100;
        of.step += 1;
        let (step, now) = (of.step, of.now_ms);
        let update = 10 + u64::try_from(step).unwrap();
        of.pane.handle_depth_event(DepthEvent::Update {
            symbol: "WINV26".to_owned(),
            generation: 1,
            event_time_ms: now,
            delta: BookDelta::new(
                update,
                update,
                vec![level(mid - (1 + step % 8) * tick, 3 + step * 13 % 80)],
                vec![level(mid + (step % 8) * tick, 3 + step * 17 % 80)],
            ),
        });
        let trade = Trade {
            agg_id: u64::try_from(step).unwrap(),
            timestamp_ms: now,
            price: Decimal::from(mid + ((step % 5) - 2) * tick),
            quantity: Decimal::from(1 + step % 9),
            side: if step % 3 == 0 { Side::Sell } else { Side::Buy },
        };
        of.pane.record_trade(&trade);
        match of.bars.last_mut() {
            Some(bar) if now - bar.open_time < BAR_MS => bar.extend(&trade),
            _ => of.bars.push(Bar::opened_by(&trade)),
        }
    }
    let axis = ((mid - 150) as f64, (mid + 150) as f64);
    let paint_axis = |of: &Recorded, frame: &Frame| {
        let viewport = &mut Viewport::new();
        viewport.set_px_per_bar(40.0);
        let (first, slots) = (frame.first_bar_index, frame.slot_count);
        let mut layout =
            ProjectedLayout::new(CHART, viewport, of.bars.len(), first, slots, LANE_PX);
        layout.trail_strip_px = STRIP_PX;
        let style = OrderflowRenderStyle::from_config(&of.pane.config, [9, 9, 9, 255]);
        let (look, on) = ((layout, style), (axis, true));
        let screen = (Some([DIVIDER + 60.0, 200.0]), 1.0);
        let depth = of
            .pane
            .depth_layers(frame, look.clone(), on, screen, &mut ());
        let bubbles = of.pane.bubble_layers(frame, look, on, &FixedMeasure, "+");
        black_box((depth, bubbles));
    };
    let ask_axis = |of: &mut Recorded| -> Frame {
        let (now, geometry) = (of.now_ms, of.geometry(CHART.height()));
        of.pane.set_replay_clock_at(now, Some(now), None);
        let (partial, closed) = of.bars.split_last().unwrap();
        let timeline = VisibleBarTimeline::new(1, 0, closed, Some(partial));
        of.pane
            .project_visible(
                timeline,
                true,
                true,
                Some(BAR_MS),
                axis,
                Some(geometry),
                &mut (),
            )
            .expect("a frame")
    };
    for _ in 0..2 {
        let _ = ask_axis(&mut of);
        of.pane.flush_for_test();
    }
    let frame = ask_axis(&mut of);

    let measure = |of: &mut Recorded, split: bool| -> (f64, f64) {
        let iters = 60;
        let started = Instant::now();
        for _ in 0..iters {
            of.now_ms += 33;
            let frame = ask_axis(of);
            if split {
                of.pane.tape_frame = Some(copy(&frame));
            }
            paint_axis(of, &frame);
        }
        let update_ms = started.elapsed().as_secs_f64() * 1_000.0 / f64::from(iters);

        let end_ms = of.now_ms - 5_000;
        of.pane.set_tape_end(TapeEnd::Past { end_ms });
        let _ = ask_axis(of);
        of.pane.flush_for_test();
        let started = Instant::now();
        for _ in 0..iters {
            of.pane.pan_tape(10.0, LANE_PX);
            let frame = ask_axis(of);
            if split {
                of.pane.tape_frame = Some(copy(&frame));
            }
            paint_axis(of, &frame);
        }
        let drag_ms = started.elapsed().as_secs_f64() * 1_000.0 / f64::from(iters);
        of.pane.set_tape_end(TapeEnd::Live);
        (update_ms, drag_ms)
    };
    let _ = frame;
    let (upd_shared, drag_shared) = measure(&mut of, false);
    let (upd_split, drag_split) = measure(&mut of, true);
    println!(
        "full_book_paint shared_update_ms={upd_shared:.3} split_update_ms={upd_split:.3} shared_drag_ms={drag_shared:.3} split_drag_ms={drag_split:.3}"
    );
}
