//! Where a mark from another pane lands on this one, and when it says it
//! could not be placed exactly.

use super::*;
use crate::DRAWING_TOOLS;
use crate::gesture::PaneSeriesRead;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;

/// Two prints to a bar, a gap of 200 ms between bars: bar 0 is 1000 … 1100,
/// bar 1 is 1300 … 1400, bar 2 is 1600 … 1700.
const PRINTS_MS: [i64; 6] = [1_000, 1_100, 1_300, 1_400, 1_600, 1_700];

fn tape(prints: &[i64]) -> ChartState {
    let mut state = ChartState::new(TICK.of(2));
    for (agg_id, timestamp_ms) in (0..).zip(prints) {
        state.ingest_live(&quantick_engine::Trade {
            agg_id,
            timestamp_ms: *timestamp_ms,
            price: 50.into(),
            quantity: 1.into(),
            side: quantick_engine::Side::Buy,
        });
    }
    state
}

/// A shared rectangle from `from_ms` to `to_ms`, as another pane placed it.
fn rectangle(from_ms: i64, to_ms: i64) -> Mark {
    let rectangle = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .expect("the rectangle is registered");
    let mut drawings = Marks::default();
    drawings.place(rectangle, ChartPoint::at_time(0.5, 40.0, Some(from_ms)));
    drawings.place(rectangle, ChartPoint::at_time(1.5, 60.0, Some(to_ms)));
    drawings.items()[0].clone()
}

fn reprojected(state: &ChartState, drawing: &Mark) -> (Vec<f32>, bool) {
    let (anchors, clamped) = reprojected_points(state, drawing);
    (anchors.iter().map(|anchor| anchor.bar).collect(), clamped)
}

fn reprojected_points(state: &ChartState, drawing: &Mark) -> (Vec<ChartPoint>, bool) {
    let spec = SpecSelector::new(TICK.of(2));
    let viewport = Viewport::new();
    let indicators = IndicatorViews::new();
    let projection = DrawingProjection {
        series: PaneSeriesRead {
            history_prefix: &[],
            state,
            spec: &spec,
        },
        viewport: &viewport,
        indicators: &indicators,
    };
    let (anchors, clamped) = projection.reproject(drawing).expect("the series has bars");
    (anchors.to_vec(), clamped)
}

/// The trader's report: a rectangle shown on all charts arrived on the
/// other chart as faded borders with no fill. Its corner fell in the quiet
/// between two of that chart's bars — after one bar's last print, before
/// the next one opened — which is inside the series, not off its end.
#[test]
fn an_instant_between_two_bars_is_on_the_series() {
    let state = tape(&PRINTS_MS);
    let (bars, clamped) = reprojected(&state, &rectangle(1_200, 1_650));

    assert!(
        !clamped,
        "a gap between two bars is not the end of the tape"
    );
    assert_eq!(
        bars,
        vec![0.5, 2.5],
        "each corner sits on the bar before it"
    );
}

/// The fade the gap fix must keep: an instant after the newest bar closed
/// really is past what this chart has seen.
#[test]
fn an_instant_past_the_newest_closed_bar_still_fades() {
    let state = tape(&PRINTS_MS[..4]);
    assert!(state.partial().is_none(), "the newest bar has closed");

    let (_, clamped) = reprojected(&state, &rectangle(1_000, 5_000));

    assert!(clamped);
}

/// A magnetic mark grabbed by its body on a mirror pane is dragged by its
/// one anchor, so it lands on the bar's extreme under the hand as on its own
/// pane; a free mark, or any other body, still translates.
#[test]
fn a_magnetic_mark_body_drag_on_a_mirror_moves_its_anchor() {
    let pick = |snap| SharedPick {
        owner: 1,
        index: 3,
        anchor: None,
        locked: false,
        magnet: false,
        snap,
    };
    for snap in [AnchorSnap::BarLow, AnchorSnap::BarHigh] {
        assert_eq!(
            shared_drag_of(&pick(snap), true),
            SharedDrag::Anchor {
                index: 3,
                anchor: 0
            }
        );
        assert_eq!(
            shared_drag_of(&pick(snap), false),
            SharedDrag::Body { index: 3 }
        );
    }
    assert_eq!(
        shared_drag_of(&pick(AnchorSnap::Pointer), true),
        SharedDrag::Body { index: 3 }
    );
    let handle = SharedPick {
        anchor: Some(1),
        ..pick(AnchorSnap::Pointer)
    };
    assert_eq!(
        shared_drag_of(&handle, false),
        SharedDrag::Anchor {
            index: 3,
            anchor: 1
        }
    );
}

/// A one-trade-per-bar tape, `count` prints a second apart from 1 000 s:
/// a market instant and a slot are the same statement on it.
fn seconds(count: i64) -> ChartState {
    let mut state = ChartState::new(TICK.of(1));
    for print in 0..count {
        state.ingest_live(&quantick_engine::Trade {
            agg_id: print.unsigned_abs(),
            timestamp_ms: 1_000_000 + print * 1_000,
            price: 50.into(),
            quantity: 1.into(),
            side: quantick_engine::Side::Buy,
        });
    }
    state
}

/// A horizontal line on bar 4 of [`seconds`], at 100.
fn line_on_bar_four() -> Marks {
    let line = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .expect("the horizontal line is registered");
    let mut drawings = Marks::default();
    drawings.place(line, ChartPoint::at_time(4.5, 100.0, Some(1_004_000)));
    drawings
}

#[test]
fn parked_legacy_note_binds_on_its_first_drawable_receiving_band() {
    use crate::{MarkShape, PaneKey, SavedDrawingExt};
    use quantick_workspace::layout_document::SavedDrawing;
    let key = DrawingBand::Indicator(PaneKey {
        kind: "cvd".into(),
        ordinal: 0,
    });
    let mut seed = Marks::default();
    seed.place_on(
        crate::DrawingTool::by_id("text").unwrap(),
        &key,
        ChartPoint::at_time(4.5, 100.0, Some(1_004_000)),
    );
    let mut saved = SavedDrawing::from_drawing(&seed.items()[0]);
    saved.shared = true;
    assert!(saved.payload.as_ref().unwrap().get("zoom").is_none());
    let mut source = Marks::default();
    source.adopt([saved.to_drawing(crate::DrawingId(1)).unwrap()]);
    source.set_text_spacing(10.0);
    let source_revision = source.revision();
    let state = seconds(20);
    let spec = SpecSelector::new(TICK.of(1));
    let indicators = IndicatorViews::new();
    let mut band = Band {
        key,
        rect: PxRect::from_min_max(Px::ZERO, crate::pos2(400.0, 200.0)),
        scale: None,
        label: "cvd".into(),
        refusal: None,
    };
    let paint = |zoom, band: &Band| {
        let mut viewport = Viewport::new();
        viewport.set_px_per_bar(zoom);
        let projection = DrawingProjection {
            series: PaneSeriesRead {
                history_prefix: &[],
                state: &state,
                spec: &spec,
            },
            viewport: &viewport,
            indicators: &indicators,
        };
        let mut font = None;
        let before_pick = SavedDrawing::from_drawing(&source.items()[0]);
        let _ = projection.drawing_pick_at(&source, crate::pos2(100.0, 100.0), band, 400.0, 20);
        assert_eq!(SavedDrawing::from_drawing(&source.items()[0]), before_pick);
        projection.shared_scenes(
            (
                SharedSource {
                    drawings: &source,
                    content_editing: None,
                },
                None,
            ),
            std::slice::from_ref(band),
            (400.0, 20),
            (
                &UNMEASURED,
                quantick_appearance::ResolvedTheme::bundled_dark(),
            ),
            &mut |_, scene| {
                font = scene.shapes.iter().find_map(|shape| match shape {
                    MarkShape::Text { font, .. } => Some(font.size_px),
                    _ => None,
                });
            },
        );
        font
    };
    assert_eq!(paint(10.0, &band), None);
    assert_eq!(source.revision(), source_revision);
    assert!(
        SavedDrawing::from_drawing(&source.items()[0])
            .payload
            .unwrap()
            .get("zoom")
            .is_none()
    );
    band.scale = Some(quantick_chart::geometry::PriceScale::from_range(
        0.0, 200.0, 0.0, 200.0,
    ));
    // The source stays parked. The companion alone can now show the text.
    assert_eq!(paint(20.0, &band), Some(12.0));
    assert_eq!(paint(10.0, &band), Some(6.0));
    assert_eq!(source.revision(), source_revision + 1);
    let persisted = SavedDrawing::from_drawing(&source.items()[0])
        .payload
        .unwrap();
    assert_eq!(persisted["zoom"]["px_per_bar"].as_float(), Some(20.0));
}

/// Apply `edit`, made on another pane, to `drawings` on the [`seconds`] tape.
fn apply(drawings: &mut Marks, edit: SharedEdit) {
    let state = seconds(20);
    let spec = SpecSelector::new(TICK.of(1));
    let viewport = Viewport::new();
    let indicators = IndicatorViews::new();
    SharedMarksMut {
        projection: DrawingProjection {
            series: PaneSeriesRead {
                history_prefix: &[],
                state: &state,
                spec: &spec,
            },
            viewport: &viewport,
            indicators: &indicators,
        },
        drawings,
    }
    .apply_edit(edit);
}

/// The other chart says where it put the handle in market time; this pane
/// is the one that knows which of *its* bars that is.
#[test]
fn an_anchor_moved_on_another_pane_lands_on_this_panes_own_bar() {
    let mut drawings = line_on_bar_four();
    apply(
        &mut drawings,
        SharedEdit::MoveAnchor {
            index: 0,
            anchor: 0,
            time_ms: 1_011_000,
            price: 101.5,
            time_projected: false,
        },
    );
    let point = drawings.items()[0].points[0];
    assert_eq!(point.time_ms, Some(1_011_000));
    assert_eq!(point.bar, 11.5, "resolved into this pane's bar 11");
    assert!((point.price - 101.5).abs() < f64::EPSILON);
}

/// A body drag is said in market time: three seconds is three bars on a
/// one-trade-per-bar cut.
#[test]
fn a_body_drag_on_another_pane_moves_every_anchor_by_the_same_time() {
    let mut drawings = line_on_bar_four();
    apply(
        &mut drawings,
        SharedEdit::Translate {
            index: 0,
            delta_ms: 3_000,
            delta_price: 2.0,
            time_projected: false,
        },
    );
    let point = drawings.items()[0].points[0];
    assert_eq!(point.time_ms, Some(1_007_000));
    assert_eq!(point.bar, 7.5);
    assert!((point.price - 102.0).abs() < f64::EPSILON);
}

/// A lock protects the geometry from both charts, and a drag back past the
/// first bar this pane holds moves nothing at all rather than half a shape.
#[test]
fn a_locked_mark_or_an_unplaceable_drag_moves_nothing() {
    let mut locked = line_on_bar_four();
    locked.items_mut()[0].locked = true;
    let before = locked.items()[0].points.clone();
    apply(
        &mut locked,
        SharedEdit::Translate {
            index: 0,
            delta_ms: 3_000,
            delta_price: 2.0,
            time_projected: false,
        },
    );
    apply(
        &mut locked,
        SharedEdit::MoveAnchor {
            index: 0,
            anchor: 0,
            time_ms: 1_011_000,
            price: 101.5,
            time_projected: false,
        },
    );
    assert_eq!(locked.items()[0].points, before, "the lock holds");

    let mut free = line_on_bar_four();
    apply(
        &mut free,
        SharedEdit::Translate {
            index: 0,
            delta_ms: -600_000,
            delta_price: 0.0,
            time_projected: false,
        },
    );
    assert_eq!(free.items()[0].points, before, "no slot, no move");
}

/// A time the other chart projected stays projected here: an anchor moved
/// to it, an anchor a projected delta moves, and a projected anchor any
/// drag moves. Only a drag that moves no time keeps an exact anchor exact.
#[test]
fn a_projected_time_from_another_pane_is_never_saved_as_exact() {
    let translate = |delta_ms, time_projected| SharedEdit::Translate {
        index: 0,
        delta_ms,
        delta_price: 0.0,
        time_projected,
    };
    let move_to = SharedEdit::MoveAnchor {
        index: 0,
        anchor: 0,
        time_ms: 1_011_000,
        price: 101.5,
        time_projected: true,
    };
    for (projected, edit, expected, what) in [
        (false, move_to, true, "moved onto a projected instant"),
        (
            false,
            translate(3_000, true),
            true,
            "moved by a projected delta",
        ),
        (
            true,
            translate(3_000, false),
            true,
            "a projected anchor moved",
        ),
        (false, translate(0, true), false, "no time moved"),
        (false, translate(3_000, false), false, "exact throughout"),
    ] {
        let mut drawings = line_on_bar_four();
        drawings.items_mut()[0].points[0].time_projected = projected;
        apply(&mut drawings, edit);
        let point = drawings.items()[0].points[0];
        assert_eq!(point.time_projected, expected, "{what}");
    }
}

/// The mirror's side: a drag onto a projected instant says so in the edit
/// it sends, for a handle and for a body measured from or to one.
#[test]
fn a_drag_on_a_mirror_sends_the_projected_flag_with_its_instant() {
    let at = |time_ms, time_projected| ChartPoint {
        time_projected,
        ..ChartPoint::at_time(4.5, 100.0, Some(time_ms))
    };
    let mut gestures = PaneGestures {
        shared_drag: SharedDrag::Anchor {
            index: 0,
            anchor: 0,
        },
        shared_drag_owner: Some(1),
        ..Default::default()
    };
    let mut outcome = PointerOutcome::default();
    gestures.advance_shared_drag(at(1_030_000, true), &mut outcome);
    assert!(
        matches!(
            outcome.shared.edit,
            Some(SharedEdit::MoveAnchor {
                time_projected: true,
                ..
            })
        ),
        "{:?}",
        outcome.shared.edit
    );

    for (from, to, expected) in [
        (false, true, true),
        (true, false, true),
        (false, false, false),
    ] {
        gestures.shared_drag = SharedDrag::Body { index: 0 };
        gestures.shared_pointer_mark = Some(at(1_020_000, from));
        let mut outcome = PointerOutcome::default();
        gestures.advance_shared_drag(at(1_030_000, to), &mut outcome);
        let Some(SharedEdit::Translate {
            delta_ms,
            time_projected,
            ..
        }) = outcome.shared.edit
        else {
            panic!("no translate: {:?}", outcome.shared.edit);
        };
        assert_eq!(
            (delta_ms, time_projected),
            (10_000, expected),
            "{from} to {to}"
        );
    }
}

/// A mirror runs a projected anchor on past its newest bar at its own pace,
/// unfaded, where the owner draws it; an exact time there still clamps.
#[test]
fn a_projected_corner_runs_on_past_the_mirrors_newest_bar() {
    let state = tape(&PRINTS_MS);
    for (projected, expected, what) in [
        (
            true,
            (vec![0.5, 4.5], false),
            "two slots on at 300 ms a slot",
        ),
        (
            false,
            (vec![0.5, 2.5], true),
            "an exact instant past the end",
        ),
    ] {
        let mut drawing = rectangle(1_000, 2_200);
        drawing.points[1].time_projected = projected;
        assert_eq!(reprojected(&state, &drawing), expected, "{what}");
        let (anchors, _) = reprojected_points(&state, &drawing);
        assert_eq!(
            anchors[1].time_projected, projected,
            "{what}: the copy keeps its label"
        );
    }
}

/// A mark whose edge was timed at an estimate settles on this pane: exact
/// where a bar holds it, projected past the newest bar.
#[test]
fn restamping_settles_an_estimated_edge_on_this_panes_bars() {
    let state = seconds(20);
    let spec = SpecSelector::new(TICK.of(1));
    let viewport = Viewport::new();
    let indicators = IndicatorViews::new();
    for (bar, time, projected, what) in [
        (11.5, 1_011_000, false, "a bar holds it: exact"),
        (21.5, 1_021_000, true, "past the newest bar: projected"),
    ] {
        let mut drawings = line_on_bar_four();
        let estimate = ChartPoint {
            time_projected: true,
            ..ChartPoint::at_time(bar, 100.0, Some(1_000))
        };
        drawings.items_mut()[0].points[0] = estimate;
        SharedMarksMut {
            projection: DrawingProjection {
                series: PaneSeriesRead {
                    history_prefix: &[],
                    state: &state,
                    spec: &spec,
                },
                viewport: &viewport,
                indicators: &indicators,
            },
            drawings: &mut drawings,
        }
        .restamp(0);
        let point = drawings.items()[0].points[0];
        assert_eq!(
            (point.time_ms, point.time_projected),
            (Some(time), projected),
            "{what}"
        );
    }
}

/// A pick holds what its gesture needs of the mark from the press: the
/// owning pane, where it was taken, and the mark's lock, magnet and snap.
#[test]
fn a_pick_holds_the_marks_lock_magnet_and_snap() {
    let line = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .expect("registered test tool");
    let mut marks = Marks::default();
    for price in [40.0, 60.0] {
        assert!(marks.place(line, ChartPoint::at_time(1.0, price, Some(1_000))));
    }
    let mark = &mut marks.items_mut()[1];
    (mark.locked, mark.magnet) = (true, true);
    let expected = SharedPick {
        owner: 2,
        index: 1,
        anchor: Some(0),
        locked: true,
        magnet: marks.items()[1].own_magnet(),
        snap: line.anchor_snap(),
    };
    assert_eq!(SharedPick::of(2, &marks, (1, Some(0))), expected);
    let body = SharedPick::of(2, &marks, (0, None));
    assert!(
        !body.locked && !body.magnet,
        "the other mark's own: {body:?}"
    );
}

/// The selection follows the object: the focused side while it holds one,
/// else the first other side that does, else the focused side.
#[test]
fn the_selection_side_is_the_focused_one_unless_another_holds_it() {
    let sides = [0, 1, 2];
    let held = |selected: &'static [u8]| move |side: u8| selected.contains(&side);
    assert_eq!(selection_side(1, sides, held(&[1, 2])), 1, "focused first");
    assert_eq!(
        selection_side(1, sides, held(&[2, 0])),
        0,
        "then side order"
    );
    assert_eq!(selection_side(1, sides, held(&[])), 1, "none holds one");
}
