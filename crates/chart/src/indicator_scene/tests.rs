use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::{Mesh, ScenePrim};
use quantick_chart_interaction::viewport::Viewport;
use quantick_indicators::PlotStyle;

use super::*;
use crate::flow_geometry::FlowRect;
use crate::indicator_views::IndicatorView;

fn line_points(prims: &[ScenePrim]) -> Vec<Vec<[f32; 2]>> {
    let lines = prims.iter().filter_map(|prim| match prim {
        ScenePrim::Line(points, _) => Some(points.clone()),
        _ => None,
    });
    lines.collect()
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

/// Where the gutter starts in these fixtures: past the tape beside the pane.
const GUTTER_LEFT: f32 = 500.0;
/// Where the tape above the pane starts, past the candles' edge.
const TAPE_LEFT: f32 = 340.0;

/// The layers of one pane whose candles end at `right`, the tape filling the
/// rest up to the gutter.
fn pane_layers(right: f32, collapsed: bool, range: Option<(f64, f64)>) -> Vec<SceneLayer> {
    let view = IndicatorView::fixture(vec![vec![-1.0, 2.0]], Some(vec![3.0]));
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right,
        total: 3,
    };
    let rect = FlowRect {
        left: 0.0,
        top: 0.0,
        right,
        bottom: 80.0,
    };
    let frame = PaneFrame {
        rect,
        collapsed,
        tape: Some([TAPE_LEFT, GUTTER_LEFT]),
        gutter: FlowRect {
            left: GUTTER_LEFT,
            right: GUTTER_LEFT + 60.0,
            ..rect
        },
        background: PremultipliedRgba::from_rgb(0, 0, 0),
        grid: PremultipliedRgba::from_rgb(9, 9, 9),
        chevron: ">",
    };
    let window = PlotWindow {
        start: 0,
        end: 3,
        partial_slot: Some(2),
    };
    pane_scene(&frame, &view, &x, range, window, &FixedMeasure)
}

fn texts_of(layers: &[SceneLayer]) -> Vec<&str> {
    let prims = layers.iter().map(|layer| &layer.prims);
    prims
        .flat_map(|prims| quantick_appearance::scene::texts(prims))
        .collect()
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
            tape: None,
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

#[test]
fn a_collapsed_pane_writes_its_name_and_value_but_no_curve() {
    let layers = pane_layers(300.0, true, Some((-2.0, 3.0)));
    assert_eq!(texts_of(&layers), ["> test", "3"]);
    let mut prims = layers.iter().flat_map(|layer| &layer.prims);
    assert!(prims.all(|prim| !matches!(prim, ScenePrim::Line(..))));
}

/// A pane ends with the candles: open, collapsed or warming up, everything it
/// draws is clipped at their right edge or stands in the gutter, and the strip
/// under the tape between the two stays empty below the one line that closes
/// the tape's bottom edge.
#[test]
fn a_pane_paints_nothing_under_the_tape() {
    let right = 300.0;
    let range = Some((-2.0, 4.0));
    for (collapsed, range) in [(false, range), (true, range), (false, None)] {
        for layer in pane_layers(right, collapsed, range) {
            if let Some(clip) = layer.clip {
                assert!(clip.right <= right, "a clip reaches the tape's side");
                continue;
            }
            let closing = [[TAPE_LEFT, 0.0], [GUTTER_LEFT, 0.0]];
            let (edge, prims): (Vec<_>, Vec<_>) = (layer.prims.iter())
                .partition(|prim| matches!(prim, ScenePrim::Segment(ends, _) if *ends == closing));
            assert_eq!(edge.len(), usize::from(!layer.axes), "one closing line");
            for prim in prims {
                let xs = match prim {
                    ScenePrim::Rect([left, _, right, _], ..) => vec![*left, *right],
                    ScenePrim::Segment(ends, _) => ends.iter().map(|end| end[0]).collect(),
                    ScenePrim::Text(run) => vec![run.at[0]],
                    other => panic!("unclipped: {other:?}"),
                };
                assert!(
                    xs.iter().all(|x| *x <= right) || xs.iter().all(|x| *x >= GUTTER_LEFT),
                    "{prim:?} stands under the tape"
                );
            }
        }
    }
}
