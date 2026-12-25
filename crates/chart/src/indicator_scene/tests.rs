use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::{Mesh, ScenePrim};
use quantick_chart_interaction::viewport::Viewport;
use quantick_indicators::PlotStyle;

use super::pane::{LaneFrame, LaneWindow};
use super::*;
use crate::flow_geometry::FlowRect;
use crate::indicator_session::LaneSample;
use crate::indicator_views::IndicatorView;

fn lane_of(steps: &[(i64, usize)]) -> LaneFrame<'_> {
    let rect = FlowRect {
        left: 100.0,
        top: 0.0,
        right: 200.0,
        bottom: 50.0,
    };
    LaneFrame {
        rect,
        start_ms: 1_000,
        end_ms: 2_000,
        steps,
    }
}

fn lane_prims(view: &IndicatorView, steps: &[(i64, usize)]) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    pane::lane_plots(&mut prims, view, &lane_of(steps), &|v| 100.0 - v as f32);
    prims
}

fn line_points(prims: &[ScenePrim]) -> Vec<Vec<[f32; 2]>> {
    let lines = prims.iter().filter_map(|prim| match prim {
        ScenePrim::Line(points, _) => Some(points.clone()),
        _ => None,
    });
    lines.collect()
}

/// The lane is a linear map of tape time onto its band, the tape's own
/// mapping, which is why a pane's curve sits under the prints it was computed
/// from. Instants outside the window clamp to the edges; a zero-width window
/// (a stalled feed) must not divide by zero.
#[test]
fn a_lane_maps_tape_time_linearly_and_clamps_outside_its_window() {
    let lane = lane_of(&[]);
    let rows = [
        (1_000, 100.0, "the window's start"),
        (2_000, 200.0, "the live edge"),
        (1_500, 150.0, "halfway is halfway"),
        (0, 100.0, "older than the window"),
        (9_999, 200.0, "past the live edge"),
    ];
    for (ms, x, row) in rows {
        assert!((lane.x(ms) - x).abs() < 1e-3, "{row}");
    }
    let stalled = LaneFrame {
        start_ms: 5_000,
        end_ms: 5_000,
        ..lane_of(&[])
    };
    assert!(stalled.x(5_000).is_finite() && stalled.x(1).is_finite());
}

/// The rungs are a line across the band at their own instants: 1_200, 1_600
/// and 2_000 ms across a 1_000 ms window on a 100 px band.
#[test]
fn the_rungs_are_drawn_across_the_lane_band() {
    let mut with_lane = IndicatorView::fixture(vec![vec![1.0, 2.0]], Some(vec![3.0]));
    let sample = |close_time, value| LaneSample {
        close_time,
        values: vec![value],
    };
    with_lane.lane = vec![sample(1_200, 2.2), sample(1_600, 2.8), sample(2_000, 3.0)];
    let lines = line_points(&lane_prims(&with_lane, &[]));
    let xs: Vec<f32> = lines.iter().flatten().map(|point| point[0]).collect();
    assert_eq!(xs, [120.0, 160.0, 200.0], "each rung at its own instant");

    let bare = IndicatorView::fixture(vec![vec![1.0, 2.0]], Some(vec![3.0]));
    assert!(lane_prims(&bare, &[]).is_empty(), "no rungs, no curve");
}

/// A committed value holds until the next close and then steps: a slanted
/// line between two closes would claim an intra-bar path nobody recorded.
#[test]
fn committed_values_step_across_the_lane_instead_of_interpolating() {
    let pane = IndicatorView::fixture(vec![vec![10.0, 20.0]], None);
    let lines = line_points(&lane_prims(&pane, &[(1_200, 0), (1_600, 1)]));
    // Rows 0 and 1 sit at y 90 and 80; the hold puts y 90 at the second
    // close's x before the step up to 80.
    let expected = [[120.0, 90.0], [160.0, 90.0], [160.0, 80.0], [200.0, 80.0]];
    assert_eq!(lines, [expected.to_vec()]);
}

/// Histograms and markers keep to the history pane: a column is a statement
/// about one bar at that bar's width, and the lane has none to honour.
#[test]
fn bar_shaped_plots_stay_out_of_the_lane() {
    let mut pane = IndicatorView::fixture(vec![vec![1.0, 2.0]], None);
    pane.descriptor.plots[0].style = PlotStyle::Histogram;
    pane.lane = vec![LaneSample {
        close_time: 1_500,
        values: vec![2.5],
    }];
    assert!(lane_prims(&pane, &[(1_200, 0)]).is_empty());
}

fn scene_of(view: &IndicatorView, preview_slot: Option<usize>) -> Vec<ScenePrim> {
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right: 400.0,
        total: 6,
    };
    let window = PlotWindow {
        start: 0,
        end: 5,
        partial_slot: preview_slot,
    };
    let scale = crate::geometry::PriceScale::from_range(0.0, 10.0, 0.0, 100.0);
    let extents = |_| None;
    let views = std::iter::once(view);
    overlays_scene(views, &x, &scale, window, (0.0, 100.0), &extents)
}

/// The honesty claim of the module header: a NaN in the middle of a column
/// yields two runs of real points, never one line drawn over the missing bar.
#[test]
fn a_gap_breaks_the_polyline_instead_of_interpolating_across_it() {
    let column = vec![1.0, 2.0, f64::NAN, 4.0, 5.0];
    let lines = line_points(&scene_of(&IndicatorView::fixture(vec![column], None), None));
    let sizes: Vec<usize> = lines.iter().map(Vec::len).collect();
    assert_eq!(sizes, [2, 2], "two segments, one gap");
}

/// The forming bar's value joins only when its slot is the one right after
/// the last committed cell; a stale preview would bridge a bar with no value.
#[test]
fn the_preview_joins_the_line_only_at_the_slot_after_the_last_cell() {
    let view = IndicatorView::fixture(vec![vec![1.0, 2.0, 3.0]], Some(vec![4.0]));
    let joined = line_points(&scene_of(&view, Some(3)));
    assert_eq!(joined.iter().map(Vec::len).collect::<Vec<_>>(), [4]);
    let stale = line_points(&scene_of(&view, Some(5)));
    assert_eq!(stale.iter().map(Vec::len).collect::<Vec<_>>(), [3]);
}

/// A histogram is one mesh however many bars, so a zoomed-out frame does not
/// pay one tessellation per bar.
#[test]
fn a_histogram_is_one_mesh() {
    let mut view = IndicatorView::fixture(vec![vec![1.0, -2.0, 3.0]], None);
    view.descriptor.plots[0].style = PlotStyle::Histogram;
    let prims = scene_of(&view, None);
    let meshes: Vec<&Mesh> = prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Mesh(mesh) => Some(mesh),
            _ => None,
        })
        .collect();
    assert_eq!(meshes.len(), 1);
    assert_eq!(meshes[0].indices.len(), 3 * 6);
    let _: PremultipliedRgba = meshes[0].vertices[0].1;
}

#[test]
fn a_collapsed_pane_writes_its_name_and_value_but_no_curve() {
    let view = IndicatorView::fixture(vec![vec![1.0, 2.0]], None);
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right: 400.0,
        total: 2,
    };
    let rect = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 300.0,
        bottom: 20.0,
    };
    let frame = PaneFrame {
        rect,
        lane: None,
        collapsed: true,
        gutter: FlowRect {
            left: 300.0,
            right: 360.0,
            ..rect
        },
        background: PremultipliedRgba::from_rgb(0, 0, 0),
        grid: PremultipliedRgba::from_rgb(9, 9, 9),
        chevron: ">",
    };
    let window = PlotWindow {
        start: 0,
        end: 2,
        partial_slot: None,
    };
    let layers = pane_scene(&frame, &view, &x, Some((0.0, 3.0)), window, &FixedMeasure);
    let texts: Vec<&str> = layers
        .iter()
        .flat_map(|layer| quantick_appearance::scene::texts(&layer.prims))
        .collect();
    assert_eq!(texts, ["> test", "2"]);
    let lines = layers.iter().flat_map(|layer| &layer.prims);
    assert!(
        lines
            .clone()
            .all(|prim| !matches!(prim, ScenePrim::Line(..)))
    );
}

/// A pane beside a closed price axis writes no value past its edge: a ruler
/// tick on the strip for each, and the same gridlines.
#[test]
fn a_pane_beside_a_closed_axis_ticks_instead_of_labelling() {
    let view = IndicatorView::fixture(vec![vec![1.0, 2.0]], None);
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right: 400.0,
        total: 2,
    };
    let rect = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 300.0,
        bottom: 100.0,
    };
    let window = PlotWindow {
        start: 0,
        end: 2,
        partial_slot: None,
    };
    let drawn = |width: f32| {
        let frame = PaneFrame {
            rect,
            lane: None,
            collapsed: false,
            gutter: FlowRect {
                left: 300.0,
                right: 300.0 + width,
                ..rect
            },
            background: PremultipliedRgba::from_rgb(0, 0, 0),
            grid: PremultipliedRgba::from_rgb(9, 9, 9),
            chevron: ">",
        };
        let layers = pane_scene(&frame, &view, &x, Some((0.0, 3.0)), window, &FixedMeasure);
        let prims: Vec<_> = layers.into_iter().flat_map(|layer| layer.prims).collect();
        let ticks = (prims.iter())
            .filter(|prim| matches!(prim, ScenePrim::Segment([[300.0, _], [303.0, _]], _)));
        (
            quantick_appearance::scene::texts(&prims).count(),
            ticks.count(),
        )
    };
    let ((open, none), (closed, ticks)) = (drawn(60.0), drawn(5.0));
    assert_eq!(none, 0);
    assert!(
        ticks > 0 && open == closed + ticks,
        "{open} {closed} {ticks}"
    );
}

/// One print's bar, closed at `ms`: the engine's own fold.
fn bar_closing_at(ms: i64) -> quantick_engine::Bar {
    quantick_engine::Bar::opened_by(&quantick_engine::Trade {
        agg_id: ms as u64,
        timestamp_ms: ms,
        price: rust_decimal::Decimal::ONE,
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    })
}

/// A stalled or unreported window still spans a millisecond, so the lane's
/// time mapping always has a width to divide by.
#[test]
fn lane_window_never_spans_less_than_a_millisecond() {
    for (window_ms, row) in [(0, "an empty window"), (-5, "a negative window")] {
        let lane = LaneWindow::new(150.0, 2_000, window_ms);
        assert_eq!((lane.start_ms, lane.end_ms), (1_999, 2_000), "{row}");
    }
    assert_eq!(LaneWindow::new(150.0, 2_000, 500).start_ms, 1_500);
}

#[test]
fn lane_window_start_saturates_instead_of_wrapping() {
    let lane = LaneWindow::new(150.0, i64::MIN + 10, 1_000);
    assert_eq!(lane.start_ms, i64::MIN);
}

/// Steps are global slots: the closed bars start after a two-bar prefix.
#[test]
fn lane_steps_are_the_closes_inside_the_window_oldest_first_offset_by_the_prefix() {
    let closed: Vec<_> = [500, 1_000, 1_400, 1_800]
        .into_iter()
        .map(bar_closing_at)
        .collect();
    type Row = (i64, &'static [(i64, usize)], &'static str);
    let rows: [Row; 3] = [
        (
            1_100,
            &[(1_400, 4), (1_800, 5)],
            "the closes inside the window",
        ),
        (
            1_000,
            &[(1_000, 3), (1_400, 4), (1_800, 5)],
            "a close exactly on the start",
        ),
        (1_900, &[], "no bar closed inside the window"),
    ];
    for (start_ms, steps, row) in rows {
        let lane = LaneWindow::new(150.0, 2_000, 2_000 - start_ms);
        assert_eq!(lane.steps(&closed, 2), steps, "{row}");
    }
}

#[test]
fn lane_frame_spans_the_divider_to_the_chart_right_at_the_pane_height() {
    let steps = [(1_400, 4)];
    let frame = LaneWindow::new(150.0, 2_000, 1_000).frame(10.0, 60.0, 400.0, &steps);
    assert_eq!(
        frame.rect,
        FlowRect {
            left: 150.0,
            top: 10.0,
            right: 400.0,
            bottom: 60.0,
        },
    );
    assert_eq!((frame.start_ms, frame.end_ms), (1_000, 2_000));
    assert_eq!(frame.steps, &steps);
}
