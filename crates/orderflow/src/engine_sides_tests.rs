//! The trail and the tape asked in turn for their own price ranges: each
//! answers as an engine that heard only it, and hiding one blanks neither.
use super::*;
use crate::book_worker::SideCadences;
use crate::config::LaneSide;

type Axis = (f64, f64);
/// One field of a request changed, by its name.
type Edit = (&'static str, fn(&mut ProjectionRequest));

/// The trail shows eight times the tape's prices, so one shared set of rows
/// would group the tape's book far coarser.
const TRAIL: Axis = ((MID - 1_200) as f64, (MID + 1_200) as f64);
const TAPE: Axis = ((MID - 150) as f64, (MID + 150) as f64);
const SIDES: [LaneSide; 2] = [LaneSide::Trail, LaneSide::Tape];

/// One paint as the worker answers it, each side `Some` shown on its axis.
fn paint(
    (session, cadences): (&mut Session, &mut SideCadences),
    (trail, tape): (Option<Axis>, Option<Axis>),
) {
    let bars = session.bars.len();
    let on = |price_range| ProjectionRequest {
        price_range,
        ..request(session, 0, bars, u64::try_from(bars).unwrap())
    };
    let asked = SideRequests {
        trail: trail.map(on),
        tape: tape.map(on),
    };
    let now = session.clock(0);
    session.engine.open_sides(&asked);
    assert!(cadences.project(&mut session.engine, &asked, || now));
}

fn frame(session: &Session, side: LaneSide) -> Arc<VisibleOrderflow> {
    let published = session.engine.published();
    Arc::clone(published.frame_of(side).expect("a frame"))
}

#[test]
fn sides_asking_for_different_ranges_in_turn_each_keep_their_own_frame() {
    let fresh = || (session(3, false, 15_000), SideCadences::default());
    let (mut pane, mut trail_alone, mut tape_alone) = (fresh(), fresh(), fresh());
    for step in 0..40 {
        // Each axis moves on its own turns, the other standing still.
        let moved = |axis: Axis, on: i64| {
            let by = ((step + on) / 2 * 10) as f64;
            Some((axis.0 + by, axis.1 + by))
        };
        let (trail, tape) = (moved(TRAIL, 0), moved(TAPE, 1));
        for ((session, cadences), asked) in [
            (&mut pane, (trail, tape)),
            (&mut trail_alone, (trail, None)),
            (&mut tape_alone, (None, tape)),
        ] {
            session.delta();
            paint((session, cadences), asked);
        }
        for (side, alone) in SIDES.into_iter().zip([&trail_alone, &tape_alone]) {
            assert!(
                frame(&pane.0, side).projection == frame(&alone.0, side).projection,
                "step {step}: the {side:?} differs from the one projected alone"
            );
        }
    }
    let [trail, tape] = SIDES.map(|side| frame(&pane.0, side).projection.effective_grouping);
    assert!(trail.bucket_width > tape.bucket_width, "each its own rows");
}

/// A side hidden and shown again at other prices reads its rows there,
/// whatever the side that stayed was reading.
#[test]
fn a_side_shown_again_elsewhere_reads_its_rows_there() {
    let (mut pane, mut cadences) = (session(3, false, 15_000), SideCadences::default());
    // Within the zoom band of the tape's span, so the span alone opens no rows.
    let trail = (TAPE.0 - 100.0, TAPE.1 + 100.0);
    let elsewhere = (TAPE.0 + 900.0, TAPE.1 + 900.0);
    for asked in [
        (Some(trail), Some(TAPE)),
        (Some(trail), None),
        (Some(trail), Some(elsewhere)),
    ] {
        paint((&mut pane, &mut cadences), asked);
    }
    let read =
        |rows: Option<crate::engine::price_rows::PriceRows>| rows.and_then(|rows| rows.window());
    assert_eq!(
        read(pane.engine.settled_cache.rows),
        read(Some(crate::engine::price_rows::PriceRows::next(
            None, elsewhere
        ))),
        "the tape reads around the prices it is shown at"
    );
}

/// On one axis a single projection answers both sides. Standing apart opens
/// from it, a still paint rebuilds neither, and the side left alone keeps the
/// frame it had.
#[test]
fn sides_share_one_projection_until_their_ranges_differ() {
    let (mut pane, mut cadences) = (session(3, false, 15_000), SideCadences::default());
    let mut paint = |trail, tape| {
        paint((&mut pane, &mut cadences), (trail, tape));
        let frames = SIDES.map(|side| frame(&pane, side));
        (frames, pane.engine.settled_builds())
    };
    let ([trail, shared], builds) = paint(Some(TAPE), Some(TAPE));
    assert!(Arc::ptr_eq(&trail, &shared) && builds == 1);

    let ([own, tape], builds) = paint(Some(TRAIL), Some(TAPE));
    assert!(Arc::ptr_eq(&tape, &shared), "the trail's evicts nothing");
    assert!(!Arc::ptr_eq(&own, &shared) && builds == 2);

    let ([trail, tape], builds) = paint(Some(TRAIL), Some(TAPE));
    assert!(Arc::ptr_eq(&trail, &own) && Arc::ptr_eq(&tape, &shared) && builds == 2);

    let ([trail, _], builds) = paint(Some(TRAIL), None);
    assert!(Arc::ptr_eq(&trail, &own) && builds == 2);

    let ([trail, tape], builds) = paint(None, Some(TAPE));
    assert!(Arc::ptr_eq(&trail, &tape) && builds == 3, "the tape alone");
}

/// Whatever strips or drops the pane's frame does the same to the trail's.
#[test]
fn a_restart_and_a_reset_reach_both_sides() {
    let mut pane = session(3, false, 15_000);
    let mut cadences = SideCadences::default();
    paint((&mut pane, &mut cadences), (Some(TRAIL), Some(TAPE)));
    pane.engine.prepare_restart(GENERATION + 1, "test");
    for side in SIDES {
        let kept = frame(&pane, side);
        assert!(kept.projection.current_book.is_none(), "{side:?}");
    }
    pane.engine.reset_for_symbol("OTHER");
    let published = pane.engine.published();
    assert!(published.frame.is_none() && published.trail_frame.is_none());
}

/// The price range is not alone: a request that differs in any field gives
/// each side its own frame.
#[test]
fn a_difference_in_any_field_sets_the_sides_apart() {
    let mut pane = session(3, false, 15_000);
    let bars = pane.bars.len();
    let tape = request(&pane, 0, bars, 1);
    let edits: [Edit; 12] = [
        ("timeline_revision", |ask| ask.timeline_revision += 1),
        ("first_bar_index", |ask| ask.first_bar_index += 1),
        ("zoom_slots", |ask| ask.zoom_slots += 50),
        ("closed", |ask| ask.closed.truncate(1)),
        ("partial", |ask| ask.partial = None),
        ("lane", |ask| ask.lane = false),
        ("on_newest_bar", |ask| ask.on_newest_bar = false),
        ("lane_reference_ms", |ask| ask.lane_reference_ms = None),
        ("lane_now_ms", |ask| ask.lane_now_ms = None),
        ("lane_end_cap_ms", |ask| ask.lane_end_cap_ms = Some(1)),
        ("price_range", |ask| ask.price_range = TRAIL),
        ("dot_zoom", |ask| ask.dot_zoom = None),
    ];
    for (field, edit) in edits {
        let mut asked = SideRequests {
            trail: Some(tape.clone()),
            tape: Some(tape.clone()),
        };
        let mut cadences = SideCadences::default();
        for apart in [false, true] {
            if let Some(trail) = asked.trail.as_mut().filter(|_| apart) {
                edit(trail);
            }
            pane.engine.open_sides(&asked);
            cadences.project(&mut pane.engine, &asked, Instant::now);
            let [trail, tape] = SIDES.map(|side| frame(&pane, side));
            assert_eq!(!Arc::ptr_eq(&trail, &tape), apart, "{field}");
        }
        pane.engine.open_sides(&tape.clone().into());
    }
}
