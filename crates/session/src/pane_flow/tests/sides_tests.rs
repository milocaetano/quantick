//! The pane with a frame for each of its sides, as the worker answers sides
//! that asked for different price ranges.
use super::super::*;
use super::pane_on;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_engine::Side;
use quantick_orderflow::engine::{ProjectionRequest, SideRequests};
use std::sync::Arc;

type Pane = OrderflowPane<TestThreads>;
type Frame = Arc<VisibleOrderflow>;

const AXIS: (f64, f64) = (90.0, 210.0);

fn print(pane: &mut Pane, bar: &mut Option<Bar>, agg_id: u64) {
    let trade = Trade {
        agg_id,
        timestamp_ms: 1_000 + 200 * i64::try_from(agg_id).unwrap(),
        price: Decimal::from(150),
        quantity: Decimal::from(5),
        side: Side::Buy,
    };
    match bar {
        Some(bar) => bar.extend(&trade),
        None => *bar = Some(Bar::opened_by(&trade)),
    }
    pane.record_trade(&trade);
}

/// One paint of a settled worker: the frame the pane answers with, and each
/// side's published one.
fn paint(pane: &mut Pane, bar: &Bar) -> (Frame, [Frame; 2]) {
    pane.flush_for_test();
    let lane = pane.config.live_lane.shown_view() != LaneView::CandlesOnly;
    let timeline = VisibleBarTimeline::new(1, 0, &[], Some(bar));
    let shown = pane.project_visible(timeline, lane, true, Some(15_000), AXIS, None, &mut ());
    let own = |side| Arc::clone(pane.published().frame_of(side).expect("a frame"));
    let sides = [LaneSide::Trail, LaneSide::Tape].map(own);
    (shown.expect("a frame"), sides)
}

/// A pane whose worker holds a frame per side: the trail's over a wider range.
fn apart() -> (Pane, Option<Bar>) {
    let mut pane = pane_on("WINV26");
    let mut bar = None;
    print(&mut pane, &mut bar, 1);
    let request = |price_range| ProjectionRequest {
        timeline_revision: 1,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: bar.clone(),
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(15_000),
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range,
        dot_zoom: None,
    };
    pane.worker
        .send(BookCommand::Project(Box::new(SideRequests {
            trail: Some(request((0.0, 1_000.0))),
            tape: Some(request(AXIS)),
        })));
    // A reset that arrives without a new layout leaves the sides apart.
    pane.flush_for_test();
    pane.worker
        .send(BookCommand::ApplyGroupingNow(Decimal::from(5)));
    print(&mut pane, &mut bar, 2);
    (pane, bar)
}

#[test]
fn both_frames_advance_and_the_side_left_alone_paints_its_own() {
    let (mut pane, mut bar) = apart();
    let window = |frame: &Frame| frame.projection.price_window;
    let (shown, before) = paint(&mut pane, bar.as_ref().unwrap());
    assert_ne!(window(&before[0]), window(&before[1]), "each its own rows");
    assert_eq!(window(&shown), window(&before[0]), "the trail's is shown");

    print(&mut pane, &mut bar, 3);
    paint(&mut pane, bar.as_ref().unwrap());
    let (_, after) = paint(&mut pane, bar.as_ref().unwrap());
    let edge = |frame: &Frame| frame.live_edge.expect("a lane").now_ms;
    for (before, after) in before.iter().zip(&after) {
        assert!(edge(after) > edge(before), "both sides follow the print");
    }

    assert!(pane.set_lane_view(LaneView::TapeOnly));
    for _ in 0..2 {
        let (shown, _) = paint(&mut pane, bar.as_ref().unwrap());
        assert_eq!(window(&shown), window(&after[1]), "never the trail's");
    }
    assert!(pane.published().trail_frame.is_none(), "the tape alone");
}
