//! The placement state machine on plain frames: the cursor and refusal it
//! asks for, the 12 px release that completes a dragged-out object, and the
//! freehand stroke's 4 px step.

use super::*;
use crate::chart::PriceScale;
use crate::gesture::{Bands, PaneSeriesRead};
use crate::{NullPresetHost, pos2};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::bar_registry::definitions::TICK;

fn with_projection(test: impl FnOnce(&DrawingProjection<'_>, &Bands)) {
    with_prints(&[50; 10], test);
}

/// [`with_projection`] over a tick:10 tape of one print at each of `prices`.
fn with_prints(prices: &[i64], test: impl FnOnce(&DrawingProjection<'_>, &Bands)) {
    let spec = SpecSelector::new(TICK.of(10));
    let mut state = ChartState::new(TICK.of(10));
    for (agg_id, price) in (0..).zip(prices) {
        state.ingest_live(&quantick_engine::Trade {
            agg_id,
            timestamp_ms: 1000 + agg_id as i64 * 100,
            price: (*price).into(),
            quantity: 1.into(),
            side: quantick_engine::Side::Buy,
        });
    }
    let viewport = Viewport::new();
    let indicators = IndicatorViews::new();
    let projection = DrawingProjection {
        series: PaneSeriesRead {
            history_prefix: &[],
            state: &state,
            spec: &spec,
        },
        viewport: &viewport,
        indicators: &indicators,
    };
    let bands = smallvec::smallvec![
        Band {
            key: DrawingBand::Price,
            rect: PxRect::from_min_max(Px::default(), pos2(400.0, 200.0)),
            scale: Some(PriceScale::from_range(0.0, 100.0, 0.0, 200.0)),
            label: "price".into(),
            refusal: None,
        },
        Band {
            key: DrawingBand::Price,
            rect: PxRect::from_min_max(pos2(0.0, 200.0), pos2(400.0, 260.0)),
            scale: None,
            label: "warming".into(),
            refusal: Some("still warming up"),
        },
    ];
    test(&projection, &bands);
}

/// The pointer as one frame reads it: hovering `at`, optionally pressing or
/// releasing there.
fn frame<'a>(bands: &'a Bands, at: Px, pressed: bool, released: bool) -> PlacementFrame<'a> {
    PlacementFrame {
        bands,
        surface: placement_surface(bands),
        history_right: 400.0,
        hover: Some(at),
        surface_active: true,
        latest: Some(at),
        pressed: pressed.then_some(at),
        released: released.then_some(at),
        down: pressed || !released,
        over_chrome: &|_| false,
        on_pane_chrome: &|_| false,
    }
}

fn update(
    gestures: &mut PaneGestures,
    store: &mut Marks,
    projection: &DrawingProjection<'_>,
    frame: PlacementFrame<'_>,
    tool: &str,
) -> PlacementOutcome {
    gestures.update_placement(
        store,
        projection,
        frame,
        PlacementOptions {
            tool: DrawingTool::by_id(tool),
            magnet: false,
            constrain: Constrain::Free,
            parked_position: None,
        },
        PlacementDefaults {
            presets: &NullPresetHost,
            repeat: false,
        },
    )
}

#[test]
fn an_armed_tool_asks_for_a_crosshair_and_a_refusing_band_says_why() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let drawable = update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, pos2(100.0, 100.0), false, false),
            "trend-line",
        );
        assert_eq!(drawable.cursor, Some(GestureCursor::Crosshair));
        assert_eq!(drawable.refusal, None);
        assert_eq!(gestures.band_hint, Some(bands[0].rect));
        let refusing = update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, pos2(100.0, 230.0), false, false),
            "trend-line",
        );
        assert_eq!(refusing.cursor, Some(GestureCursor::NotAllowed));
        assert_eq!(refusing.refusal, Some("still warming up"));
        let mut idle = frame(bands, pos2(100.0, 100.0), false, false);
        idle.surface_active = false;
        let idle = update(&mut gestures, &mut store, projection, idle, "trend-line");
        assert_eq!(idle.cursor, None, "an unhovered surface sets no cursor");
    });
}

/// The armed pencil shows itself, in the colour its next stroke opens with;
/// a refusing band still says no.
#[test]
fn an_armed_pencil_asks_for_a_pencil_cursor_in_its_stroke_colour() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let brush = DrawingTool::by_id("brush").expect("the brush is registered");
        let opening = store.preset_context(&NullPresetHost).new_drawing(brush);
        let at = pos2(100.0, 100.0);
        let drawable = update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, at, false, false),
            "brush",
        );
        assert_eq!(
            drawable.cursor,
            Some(GestureCursor::Pencil(opening.style.color))
        );
        let at = pos2(100.0, 230.0);
        let refusing = update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, at, false, false),
            "brush",
        );
        assert_eq!(refusing.cursor, Some(GestureCursor::NotAllowed));
    });
}

#[test]
fn a_release_completes_a_dragged_object_only_from_twelve_pixels() {
    with_projection(|projection, bands| {
        for (travel, completes) in [(DRAWING_DRAG_COMPLETES_PX - 0.5, false), (12.0, true)] {
            let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
            let start = pos2(100.0, 100.0);
            update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, start, true, false),
                "trend-line",
            );
            assert_eq!(store.draft_len(), 1);
            let end = pos2(start.x + travel, start.y);
            let release = update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, end, false, true),
                "trend-line",
            );
            assert_eq!(
                store.items().len(),
                usize::from(completes),
                "travel {travel}"
            );
            assert_eq!(release.completion.arm_pointer, completes, "travel {travel}");
            assert_eq!(gestures.press_position, None);
        }
    });
}

/// Every two-point tool that advertises "click two points or drag" finishes
/// on one press-drag-release: the first anchor at the press, the second at
/// the release, and the pointer re-armed.
#[test]
fn every_two_point_tool_completes_on_one_drag() {
    with_projection(|projection, bands| {
        for tool in ["trend-line", "fixed-range-profile", "measure"] {
            let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
            let (start, end) = (pos2(100.0, 60.0), pos2(300.0, 140.0));
            update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, start, true, false),
                tool,
            );
            let release = update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, end, false, true),
                tool,
            );
            let [object] = store.items() else {
                panic!("{tool}: one drag places one finished object");
            };
            assert_eq!(object.points.len(), 2, "{tool}: both anchors down");
            assert!(
                (object.points[0].bar - object.points[1].bar).abs() >= 1.0,
                "{tool}: the anchors span the drag: {:?}",
                object.points
            );
            assert!(release.completion.arm_pointer, "{tool}");
        }
    });
}

#[test]
fn a_freehand_stroke_records_a_point_only_every_four_pixels() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let start = pos2(100.0, 100.0);
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, start, true, false),
            "brush",
        );
        assert_eq!(store.draft_len(), 1);
        let near = pos2(start.x + FREEHAND_MIN_STEP_PX - 0.5, start.y);
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, near, false, false),
            "brush",
        );
        assert_eq!(store.draft_len(), 1, "under the step records nothing");
        let far = pos2(start.x + FREEHAND_MIN_STEP_PX, start.y);
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, far, false, false),
            "brush",
        );
        assert_eq!(store.draft_len(), 2);
    });
}

/// The magnet reads the forming bar: a trend line armed over the bar still
/// printing previews its low, and the press commits that same snapped anchor.
#[test]
fn the_magnet_previews_and_commits_a_snap_on_the_forming_bar() {
    with_prints(&[50, 60, 40], |projection, bands| {
        assert_eq!(projection.series.closed_slots(), 0, "one forming bar");
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let x = projection.viewport.x_at_bar_position(0.0, 400.0, 1);
        let at = pos2(x, bands[0].scale.as_ref().unwrap().y(41.0));
        let mut magnet = |gestures: &mut PaneGestures, pressed: bool| {
            gestures.update_placement(
                &mut store,
                projection,
                frame(bands, at, pressed, false),
                PlacementOptions {
                    tool: DrawingTool::by_id("trend-line"),
                    magnet: true,
                    constrain: Constrain::Free,
                    parked_position: None,
                },
                PlacementDefaults {
                    presets: &NullPresetHost,
                    repeat: false,
                },
            );
        };
        magnet(&mut gestures, false);
        assert_eq!(
            gestures.hover.map(|point| point.price),
            Some(40.0),
            "the preview"
        );
        magnet(&mut gestures, true);
        let draft = store.draft().expect("the press placed the first anchor");
        assert_eq!(draft.points[0].price, 40.0, "the commit");
    });
}

/// A magnetic buy/sell mark hangs from the forming bar's own extreme — the
/// live use of the tool — and without the magnet keeps the pointer's price.
#[test]
fn a_magnetic_mark_on_the_forming_bar_hangs_from_its_extreme() {
    with_prints(&[50, 60, 40], |projection, bands| {
        assert_eq!(projection.series.closed_slots(), 0, "one forming bar");
        let x = projection.viewport.x_at_bar_position(0.0, 400.0, 1);
        let at = pos2(x, bands[0].scale.as_ref().unwrap().y(45.0));
        let commit = |tool: &str, magnet: bool| {
            let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
            gestures.update_placement(
                &mut store,
                projection,
                frame(bands, at, true, false),
                PlacementOptions {
                    tool: DrawingTool::by_id(tool),
                    magnet,
                    constrain: Constrain::Free,
                    parked_position: None,
                },
                PlacementDefaults {
                    presets: &NullPresetHost,
                    repeat: false,
                },
            );
            let [mark] = store.items() else {
                panic!("{tool} commits on the press");
            };
            mark.points[0].price
        };
        assert_eq!(commit("arrow-mark-up", true), 40.0, "the forming low");
        assert_eq!(commit("arrow-mark-down", true), 60.0, "the forming high");
        for tool in ["arrow-mark-up", "arrow-mark-down"] {
            let free = commit(tool, false);
            assert!((free - 45.0).abs() < 0.01, "{tool} free stays at {free}");
        }
    });
}

/// A held stroke takes its last allowed point and refuses the next.
#[test]
fn a_freehand_stroke_stops_at_its_point_cap() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let at = |gestures: &mut PaneGestures, store: &mut Marks, x: f32, released: bool| {
            let pressed = x == 10.0;
            let frame = frame(bands, pos2(x, 100.0), pressed, released);
            update(gestures, store, projection, frame, "brush");
        };
        at(&mut gestures, &mut store, 10.0, false);
        let origin = store.draft().unwrap().points[0];
        let brush = DrawingTool::by_id("brush").unwrap();
        for index in 1..FREEHAND_MAX_POINTS - 1 {
            let bar = origin.bar + index as f32 * 0.01;
            assert!(!store.place(brush, ChartPoint { bar, ..origin }));
        }
        for x in [14.0, 18.0] {
            at(&mut gestures, &mut store, x, false);
            assert_eq!(store.draft_len(), FREEHAND_MAX_POINTS, "at {x}");
        }
        at(&mut gestures, &mut store, 18.0, true);
        assert_eq!(store.items()[0].points.len(), FREEHAND_MAX_POINTS);
    });
}

/// The pencil stays in the hand after a stroke even with repeat off: only
/// picking it again on the rail puts it down.
#[test]
fn a_finished_stroke_keeps_the_pencil_armed() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let start = pos2(100.0, 100.0);
        let end = pos2(start.x + 4.0 * FREEHAND_MIN_STEP_PX, start.y);
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, start, true, false),
            "brush",
        );
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, end, false, false),
            "brush",
        );
        let release = update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, end, false, true),
            "brush",
        );
        assert_eq!(store.items().len(), 1, "the stroke was kept");
        assert_eq!(store.undo_depth(), 1, "the whole stroke is one undo entry");
        assert!(!release.completion.arm_pointer);
    });
}

/// With the pencil armed, the finished stroke stays selected until the next
/// press on the chart outside it, which takes the selection away: a click
/// there leaves nothing selected, so the pencil's own bar takes over from the
/// stroke's. A press on the stroke itself keeps it, and its bar.
#[test]
fn a_pencil_press_outside_the_finished_stroke_takes_its_selection_away() {
    let start = pos2(100.0, 100.0);
    let end = pos2(start.x + 4.0 * FREEHAND_MIN_STEP_PX, start.y);
    let on_it = pos2(start.x + 2.0 * FREEHAND_MIN_STEP_PX, start.y);
    for (row, press, kept) in [
        ("outside it", pos2(300.0, 50.0), None),
        ("on it", on_it, Some(0)),
    ] {
        with_projection(|projection, bands| {
            let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
            for (at, pressed, released) in [
                (start, true, false),
                (end, false, false),
                (end, false, true),
                (press, true, false),
            ] {
                update(
                    &mut gestures,
                    &mut store,
                    projection,
                    frame(bands, at, pressed, released),
                    "brush",
                );
            }
            assert_eq!(store.selected(), kept, "{row}");
        });
    }
}

/// A pencil press released where it began is a click that missed: it leaves
/// neither an object nor a draft behind.
#[test]
fn a_freehand_click_that_never_moved_leaves_nothing() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let at = pos2(100.0, 100.0);
        for (pressed, released) in [(true, false), (false, true)] {
            let frame = frame(bands, at, pressed, released);
            update(&mut gestures, &mut store, projection, frame, "brush");
        }
        assert!(store.items().is_empty());
        assert!(store.draft().is_none());
    });
}

/// A stroke belongs to the band its first point landed in: a hand that runs
/// off it is held to the band's edge, never read in another band's units.
#[test]
fn a_freehand_stroke_stays_on_the_band_it_started_in() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let path = [
            (100.0, 100.0),
            (130.0, 600.0),
            (160.0, 600.0),
            (190.0, 600.0),
        ];
        for (index, (x, y)) in path.into_iter().enumerate() {
            let frame = frame(bands, pos2(x, y), index == 0, false);
            update(&mut gestures, &mut store, projection, frame, "brush");
        }
        let release = frame(bands, pos2(220.0, 110.0), false, true);
        update(&mut gestures, &mut store, projection, release, "brush");
        let prices: Vec<f64> = store.items()[0].points.iter().map(|p| p.price).collect();
        assert_eq!(prices.len(), 4, "{prices:?}");
        assert!(
            prices[1..].iter().all(|price| price.abs() < 1e-6),
            "{prices:?}"
        );
    });
}

/// Shift lays a dragged ruler level to the bit: the far end copies the near
/// price rather than reading it back off the screen, where the magnet would
/// pull it onto the print under it.
#[test]
fn a_levelled_ruler_copies_its_near_price_under_the_magnet() {
    let tape: Vec<i64> = [50; 20].into_iter().chain([46; 10]).collect();
    with_prints(&tape, |projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let total = projection.series.slots();
        let x = |bar: f32| projection.viewport.x_at_bar_position(bar, 400.0, total);
        let y = bands[0].scale.as_ref().unwrap().y(50.0);
        for (at, pressed) in [(pos2(x(0.5), y), true), (pos2(x(2.5), y - 60.0), false)] {
            gestures.update_placement(
                &mut store,
                projection,
                frame(bands, at, pressed, !pressed),
                PlacementOptions {
                    tool: DrawingTool::by_id("measure"),
                    magnet: true,
                    constrain: Constrain::Level,
                    parked_position: None,
                },
                PlacementDefaults {
                    presets: &NullPresetHost,
                    repeat: false,
                },
            );
        }
        let points = &store.items()[0].points;
        assert_eq!(points[0].price, points[1].price, "{points:?}");
        assert!(points[1].bar > points[0].bar, "{points:?}");
    });
}

/// A parked pointer stands in for a hand: with nothing over the surface the
/// half-placed channel still previews at that position, exactly where a real
/// pointer there would.
#[test]
fn a_parked_pointer_previews_the_draft_with_no_hand_on_the_mouse() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let (start, release) = (pos2(100.0, 150.0), pos2(300.0, 90.0));
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, start, true, false),
            "parallel-channel",
        );
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, release, false, true),
            "parallel-channel",
        );
        assert_eq!(store.draft_len(), 2, "the drag placed the corridor's line");
        update(
            &mut gestures,
            &mut store,
            projection,
            frame(bands, release, false, false),
            "parallel-channel",
        );
        let by_hand = gestures.hover.expect("a hand previews the corridor");
        let mut park = |gestures: &mut PaneGestures, parked_position| {
            let mut gone = frame(bands, release, false, false);
            gone.latest = None;
            gone.hover = None;
            gestures.update_placement(
                &mut store,
                projection,
                gone,
                PlacementOptions {
                    tool: DrawingTool::by_id("parallel-channel"),
                    magnet: false,
                    constrain: Constrain::Free,
                    parked_position,
                },
                PlacementDefaults {
                    presets: &NullPresetHost,
                    repeat: false,
                },
            );
        };
        park(&mut gestures, None);
        assert_eq!(gestures.hover, None, "no hand and no park: nothing to show");
        park(&mut gestures, Some(release));
        let parked = gestures.hover.expect("the parked pointer is previewed");
        assert_eq!(parked, by_hand, "the same point a hand at that spot gives");
    });
}

/// The parked pointer is read only where the real one is absent.
#[test]
fn a_real_pointer_takes_precedence_over_the_scenario_hand() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let (parked_at, real_at) = (pos2(300.0, 90.0), pos2(340.0, 130.0));
        let mut hover_with = |latest: Option<Px>| {
            let mut frame = frame(bands, parked_at, false, false);
            frame.latest = latest;
            gestures.update_placement(
                &mut store,
                projection,
                frame,
                PlacementOptions {
                    tool: DrawingTool::by_id("trend-line"),
                    magnet: false,
                    constrain: Constrain::Free,
                    parked_position: Some(parked_at),
                },
                PlacementDefaults {
                    presets: &NullPresetHost,
                    repeat: false,
                },
            );
            gestures.hover
        };
        let parked = hover_with(None).expect("the parked hand previews");
        let real = hover_with(Some(real_at)).expect("the real hand previews");
        assert_ne!(
            real, parked,
            "the real hand wins while it is on the surface"
        );
        assert_eq!(hover_with(None), Some(parked), "and the park returns");
    });
}

/// A drag lays the channel's trend line and the object waits for its width;
/// confirming without moving, the worst case, still commits a corridor.
#[test]
fn a_dragged_channel_is_born_a_corridor_and_not_a_line() {
    with_projection(|projection, bands| {
        let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
        let (start, release) = (pos2(100.0, 150.0), pos2(300.0, 90.0));
        for (at, pressed, released) in [(start, true, false), (release, false, true)] {
            update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, at, pressed, released),
                "parallel-channel",
            );
        }
        assert_eq!(store.draft_len(), 2, "the drag laid the trend line only");
        for (pressed, released) in [(true, false), (false, true)] {
            update(
                &mut gestures,
                &mut store,
                projection,
                frame(bands, release, pressed, released),
                "parallel-channel",
            );
        }
        let channel = store
            .items()
            .last()
            .expect("the click committed the channel");
        assert_eq!(channel.tool.id(), "parallel-channel");
        let [a, b, c] = channel.points[..] else {
            panic!("three anchors: {:?}", channel.points);
        };
        let across = f64::from(b.bar - a.bar) * (c.price - a.price)
            - (b.price - a.price) * f64::from(c.bar - a.bar);
        assert!(across.abs() > 0.0, "the width anchor is off the trend line");
    });
}

/// The channel, walked the way a trader describes it: the first click
/// anchors the trend line and moving shows only that line; the second click
/// fixes it and moving from there opens both rails; the third click places
/// the corridor on the side the pointer went, above or below.
#[test]
fn the_channel_walks_the_gesture_a_trader_describes() {
    with_projection(|projection, bands| {
        let (first, second) = (pos2(100.0, 100.0), pos2(300.0, 70.0));
        for (width, opens_below) in [(pos2(300.0, 150.0), true), (pos2(300.0, 20.0), false)] {
            let (mut gestures, mut store) = (PaneGestures::default(), Marks::default());
            let step = |gestures: &mut PaneGestures, store: &mut Marks, at: Px, click: bool| {
                for (pressed, released) in [(click, false), (false, click)] {
                    let frame = frame(bands, at, pressed, released);
                    update(gestures, store, projection, frame, "parallel-channel");
                }
            };
            step(&mut gestures, &mut store, first, true);
            assert_eq!(
                store.draft_len(),
                1,
                "the first click anchors the trend line"
            );
            step(&mut gestures, &mut store, second, false);
            assert_eq!(
                preview_lines(projection, bands, &store, gestures.hover),
                1,
                "only the line between the anchor and the pointer"
            );

            step(&mut gestures, &mut store, second, true);
            assert_eq!(
                store.draft_len(),
                2,
                "the second click fixes the trend line"
            );
            step(&mut gestures, &mut store, width, false);
            assert!(
                preview_lines(projection, bands, &store, gestures.hover) >= 2,
                "both rails follow the pointer now"
            );

            step(&mut gestures, &mut store, width, true);
            let [channel] = store.items() else {
                panic!("the third click placed the channel");
            };
            let [a, b, c] = channel.points[..] else {
                panic!("three anchors: {:?}", channel.points);
            };
            let trend =
                a.price + (b.price - a.price) * f64::from((c.bar - a.bar) / (b.bar - a.bar));
            assert_eq!(
                c.price < trend,
                opens_below,
                "the corridor opened the way the pointer moved: {:?}",
                channel.points
            );
        }
    });
}

/// How many straight strokes the draft's preview paints at `hover`.
fn preview_lines(
    projection: &DrawingProjection<'_>,
    bands: &Bands,
    store: &Marks,
    hover: Option<ChartPoint>,
) -> usize {
    let scene = projection
        .draft_scene(
            store,
            hover,
            (&bands[0], 0),
            (400.0, projection.series.slots()),
            (
                &crate::UNMEASURED,
                quantick_appearance::ResolvedTheme::bundled_dark(),
            ),
        )
        .expect("a draft on the price band previews");
    let lines = scene.scene.shapes.iter();
    lines
        .filter(|shape| matches!(shape, crate::MarkShape::Line { .. }))
        .count()
}
