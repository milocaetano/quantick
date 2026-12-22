//! A vertical drag and a price zoom over the full-depth book, the frame on
//! screen checked against each new axis before the worker answers it: the
//! heat must already cover the exposed prices, the settled half must not be
//! rebuilt, and the grouping must not flip.
use super::*;

/// A visible span the default adaptive grouping (128 rows over a 2-point
/// bucket) resolves to 10 buckets, so a 5% zoom crosses a whole multiple.
const SPAN: f64 = 2_560.0;

/// What one gesture cost.
#[derive(Debug, PartialEq, Eq)]
struct Gesture {
    /// Settled halves built during the gesture.
    builds: u64,
    /// Live halves built during the gesture: each one beyond a settled
    /// rebuild redrew the same rows only because the axis moved.
    live_builds: u64,
    /// Frames whose drawn heat did not reach every price of the new axis: a
    /// stretch painted without its book until the worker caught up.
    uncovered: usize,
    /// Frames whose grouping differs from the one before.
    regroupings: usize,
}

fn depth_session() -> Session {
    let mut config = config(false, 15_000);
    config.show_depth = true;
    session_with(4, config)
}

fn axis(center: f64, span: f64) -> (f64, f64) {
    (center - span / 2.0, center + span / 2.0)
}

/// Whether `frame`'s heat was built over every price of `axis`.
fn covers(frame: &VisibleOrderflow, axis: (f64, f64)) -> bool {
    frame.projection.price_window.is_some_and(|window| {
        window.low.to_f64().is_some_and(|low| low <= axis.0)
            && window.high.to_f64().is_some_and(|high| high >= axis.1)
    })
}

/// Cells of `frame` that land on `axis`.
fn visible_cells(frame: &VisibleOrderflow, axis: (f64, f64)) -> usize {
    let Some(window) = frame.projection.price_window else {
        return 0;
    };
    let (low, high) = (window.low.to_f64().unwrap(), window.high.to_f64().unwrap());
    let price = |y: f64| high - y * (high - low);
    frame
        .projection
        .cells
        .iter()
        .filter(|cell| price(cell.y1) < axis.1 && price(cell.y0) > axis.0)
        .count()
}

/// Draw the live chart on each of `axes` in turn, a frame 16 ms apart; the
/// first axis opens the chart and is not counted.
fn gesture(session: &mut Session, axes: &[(f64, f64)]) -> Gesture {
    let bars = session.bars.len();
    let mut ask = request(session, 0, bars, 1);
    ask.price_range = axes[0];
    let mut shown = session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let builds = session.engine.projection_builds;
    let live_builds = |engine: &BookEngine| engine.rebuilds.live.values().sum::<u64>();
    let lives = live_builds(&session.engine);
    let mut cadence = crate::book_worker::SettledCadence::default();
    let mut drag = Gesture {
        builds: 0,
        live_builds: 0,
        uncovered: 0,
        regroupings: 0,
    };
    for (frame, &moved) in axes.iter().enumerate().skip(1) {
        drag.uncovered += usize::from(!covers(&shown, moved));
        ask.price_range = moved;
        let cache_now = session.clock(16 * i64::try_from(frame).unwrap());
        let next = cadence
            .project(&mut session.engine, &ask, cache_now, || cache_now)
            .expect("a frame");
        drag.regroupings +=
            usize::from(next.projection.effective_grouping != shown.projection.effective_grouping);
        shown = next;
    }
    drag.builds = session.engine.projection_builds - builds;
    drag.live_builds = live_builds(&session.engine) - lives;
    drag
}

/// Thirty frames of a vertical drag that move the axis one screen down.
#[test]
fn a_vertical_drag_within_one_screen_reuses_the_settled_half() {
    let mut session = depth_session();
    let center = MID as f64;
    let axes: Vec<_> = (0..=30)
        .map(|step| axis(center - SPAN * f64::from(step) / 30.0, SPAN))
        .collect();
    let drag = gesture(&mut session, &axes);
    println!("vertical drag: {drag:?}");
    assert!(drag.builds <= 1, "{drag:?}");
    assert!(
        drag.live_builds <= drag.builds,
        "the live half follows the rows, not the axis: {drag:?}"
    );
    assert_eq!(drag.uncovered, 0, "{drag:?}");
    assert_eq!(drag.regroupings, 0, "{drag:?}");
}

/// The axis sliding by itself to keep a live price on screen, eased over a
/// second (`quantick_chart::price_view`): the same moves as a hand's.
#[test]
fn a_live_follow_slide_reuses_the_settled_half() {
    let mut session = depth_session();
    let center = MID as f64;
    let rest = |frame: i32| 1.0 - (-f64::from(frame) / 12.0).exp();
    let axes: Vec<_> = (0..=60)
        .map(|frame| axis(center + 0.3 * SPAN * rest(frame), SPAN))
        .collect();
    let slide = gesture(&mut session, &axes);
    println!("live follow slide: {slide:?}");
    assert!(slide.builds <= 1, "{slide:?}");
    assert!(slide.live_builds <= slide.builds, "{slide:?}");
    assert_eq!(slide.uncovered, 0, "{slide:?}");
    assert_eq!(slide.regroupings, 0, "{slide:?}");
}

/// A price zoom out and back in, 5% a notch: the grouping holds and no
/// exposed price waits for the worker.
#[test]
fn a_price_zoom_holds_the_grouping_and_the_rows() {
    let mut session = depth_session();
    let center = MID as f64;
    let notches = (0..=8).chain((0..8).rev());
    let axes: Vec<_> = notches
        .map(|notch| axis(center, SPAN * 1.05_f64.powi(notch)))
        .collect();
    let zoom = gesture(&mut session, &axes);
    println!("price zoom: {zoom:?}");
    assert!(zoom.builds <= 1, "{zoom:?}");
    assert!(zoom.live_builds <= zoom.builds, "{zoom:?}");
    assert_eq!(zoom.uncovered, 0, "{zoom:?}");
    assert_eq!(zoom.regroupings, 0, "{zoom:?}");
}

/// The overscan never costs the visible axis a cell: the cap is a budget
/// per screen, so the padded rows drop nothing the axis alone would keep.
#[test]
fn the_overscan_drops_no_cell() {
    let mut session = depth_session();
    let shown = axis(MID as f64, SPAN);
    let bars = session.bars.len();
    let mut ask = request(&session, 0, bars, 1);
    ask.price_range = shown;
    let frame = session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    println!(
        "visible cells {} of {}, dropped {}",
        visible_cells(&frame, shown),
        frame.projection.cells.len(),
        session.engine.stats.dropped_cells
    );
    assert_eq!(session.engine.stats.dropped_cells, 0, "nothing was capped");
}

/// A vertical drag over a tape held in the past reads its book once: the
/// book is read on the price rows, and the painter moves it onto each axis.
#[test]
fn a_vertical_drag_over_a_held_tape_reads_no_book() {
    let mut session = depth_session();
    let bars = session.bars.len();
    let mut ask = request(&session, 0, bars, 1);
    ask.price_range = axis(MID as f64, SPAN);
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    session
        .engine
        .set_tape_end(Some(session.latest_ms - 30_000));
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let held = session.engine.published().past_tape.expect("a held tape");
    for step in 1..=30 {
        ask.price_range = axis(MID as f64 - SPAN * f64::from(step) / 30.0, SPAN);
        session
            .engine
            .project(&ask, SettledAge::Due)
            .expect("a frame");
        let past = session.engine.published().past_tape.expect("still held");
        assert!(
            Arc::ptr_eq(&past.heat, &held.heat),
            "step {step} read the held book again"
        );
    }
}
