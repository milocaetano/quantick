//! The first visible tape frame must not depend on worker scheduling.
use super::*;
use crate::panel_test_support::TestPass as _;
use crate::worker_progress::{
    Phase, WorkerProgress,
    test_support::{Gate, Hold},
};
use quantick_engine::Side;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::PaneGeometry;
use std::sync::Arc;

#[path = "tape_memory_tests.rs"]
mod tape_memory_tests;

fn held_view(tape_only: bool) -> (OrderflowView, Arc<Gate>, Hold) {
    let gate = Gate::new();
    let hold = gate.hold(Phase::Applying);
    let (worker, run) =
        BookWorker::prepared_for_test("WINV26", WorkerProgress::with_clock(gate.clone()));
    let mut view = OrderflowView::new("WINV26");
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

fn frame(view: &mut OrderflowView, prints: &[Trade]) -> Option<Arc<VisibleOrderflow>> {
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
    )
}

fn tape(frame: &VisibleOrderflow) -> Vec<quantick_orderflow::AggressionPrimitive> {
    frame
        .tape_projection()
        .aggressions
        .iter()
        .filter(|mark| mark.live)
        .cloned()
        .collect()
}

#[test]
fn an_accepted_tape_print_is_drawable_on_the_same_frame_with_the_worker_held() {
    let (mut view, _, hold) = held_view(true);
    let trade = print(1, 1_001, 100, 3, Side::Buy);
    view.record_trade(&trade);
    let immediate = frame(&mut view, &[trade]);
    let fit = view.tape_price_range();
    let worker_has_no_frame = view.worker.published().frame.is_none();
    hold.release();
    assert!(
        worker_has_no_frame,
        "the test must not win a scheduling race"
    );
    let immediate = immediate.expect("the first print needs no worker projection");
    let marks = tape(&immediate);
    assert_eq!(marks.len(), 1);
    assert_eq!(
        (marks[0].x, marks[0].quantity, marks[0].price),
        (1.0, Decimal::from(3), Decimal::from(100))
    );
    assert_eq!(
        fit,
        Some((100.0, 100.0)),
        "pending prices feed the same-frame fit"
    );
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
    let output = egui::Context::default().test_pass(egui::RawInput::default(), |ctx| {
        view.draw_aggressions(
            &ctx.layer_painter(egui::LayerId::background()),
            rect,
            &Viewport::new(),
            1,
            &immediate,
            egui::Color32::BLACK,
            rect.width(),
            false,
            (90.0, 110.0),
            true,
        );
    });
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(shape.shape, egui::Shape::Circle(_) | egui::Shape::Mesh(_)))
    );
}
