//! The native tape's clock runs on every frame between depth updates; a
//! request that moved only that clock slides the last live half
//! ([`super::project::slide::LANE_SLIDE_MAX_MS`]) instead of building one,
//! and the slid frame is the frame a build at its edge draws.
use super::*;
use std::borrow::Cow;

use crate::LiveEdge;
use crate::projection::MarketTransform;

/// The tape's window.
const WINDOW_MS: i64 = 15_000;
/// A frame of the pane at 60 frames a second.
const FRAME_MS: i64 = 16;
/// The clock played: three seconds.
const FRAMES: usize = 190;
/// A depth update ten times a second, the rate a BTCUSDT session measured.
const UPDATE_MS: i64 = 100;

/// How far behind the clock an update's own stamp lands.
const UPDATE_LAG_MS: i64 = 5;

/// How the book moves while the clock runs.
#[derive(Clone, Copy, Debug)]
enum Book {
    /// An update every [`UPDATE_MS`].
    Busy,
    /// One update, then none: its carry expires and the slide's reach ends.
    Quiet,
}

/// A recorded session ready for the clock to run, mid-bar.
fn recorded(averaging: bool) -> Session {
    let mut session = session(4, averaging, WINDOW_MS);
    session.engine.view.leaves_tape_marks = true;
    session.advance(BAR_MS / 3);
    session
}

/// Run the clock over `session` frame by frame, recording a depth update
/// whenever `book` has one due, and hand each frame's request and answer
/// to `frame`.
fn run_clock(
    session: &mut Session,
    book: Book,
    mut frame: impl FnMut(&mut Session, &ProjectionRequest, &Arc<VisibleOrderflow>),
) -> usize {
    let mut now_ms = session.latest_ms;
    let mut updates = 0;
    for index in 0..FRAMES {
        now_ms += FRAME_MS;
        let due = match book {
            Book::Busy => session.latest_ms + UPDATE_LAG_MS + UPDATE_MS <= now_ms,
            Book::Quiet => index == 0,
        };
        if due {
            // `delta` steps the book by its own interval; land it just behind
            // the clock, as an update reaches the worker. One at the clock's
            // very instant carries nothing yet, so the frame after it builds.
            session.latest_ms = now_ms - UPDATE_LAG_MS - DELTA_MS;
            session.delta();
            updates += 1;
        }
        let mut ask = request(session, 0, session.bars.len(), 1);
        ask.lane_now_ms = Some(now_ms);
        let answer = session
            .engine
            .project(&ask, SettledAge::Recent)
            .expect("a frame");
        frame(session, &ask, &answer);
    }
    updates
}

fn live_rebuilds(engine: &BookEngine) -> u64 {
    engine.published().rebuilds.live.values().sum()
}

#[test]
fn a_clock_slide_rebuilds_the_live_half_only_for_new_data() {
    for averaging in [false, true] {
        let row = format!("averaging={averaging}");
        let mut session = recorded(averaging);
        let mut first = request(&session, 0, session.bars.len(), 1);
        first.lane_now_ms = Some(session.latest_ms + UPDATE_LAG_MS);
        session
            .engine
            .project(&first, SettledAge::Due)
            .expect("a frame");
        let (rebuilt, slid) = (
            live_rebuilds(&session.engine),
            session.engine.published().rebuilds.lane_slides,
        );
        let updates = run_clock(&mut session, Book::Busy, |_, _, _| {});
        let rebuilds = live_rebuilds(&session.engine) - rebuilt;
        let slides = session.engine.published().rebuilds.lane_slides - slid;
        assert_eq!(
            rebuilds,
            updates as u64,
            "{row}: one live build per depth update over {FRAMES} frames, the clock alone \
             builds none: {:?}",
            session.engine.published().rebuilds.live
        );
        assert_eq!(
            slides + rebuilds,
            FRAMES as u64,
            "{row}: every other frame slides"
        );
    }
}

/// What a painter draws of `frame` on the clock ending at `edge`, through
/// the map it paints with ([`MarketTransform::carrying_to_now`]): the bands,
/// the gaps and the reductions on the lane, and the best bid and ask cut to
/// the lane as segments, every position rounded to `1e-9` of the frame.
fn painted(frame: &VisibleOrderflow, edge: Option<LiveEdge>) -> Vec<String> {
    let projection = &frame.projection;
    let map =
        MarketTransform::on_clock(projection, edge, frame.slot_count).carrying_to_now(projection);
    let q = |x: f64| (x * 1e9).round() as i64;
    let opening = (frame.slot_count - 1) as f64 / frame.slot_count as f64;
    let mut drawn: Vec<String> = projection
        .cells
        .iter()
        .filter_map(|cell| map.cell(cell))
        .map(|cell| {
            let cell = cell.into_owned();
            format!(
                "cell {} {} {} {} {:?} {} {} {:?} {} {}",
                q(cell.x0),
                q(cell.x1),
                q(cell.y0),
                q(cell.y1),
                cell.side,
                cell.price_bucket,
                cell.quantity,
                (cell.intensity, cell.alpha),
                cell.carried,
                cell.current_book,
            )
        })
        .collect();
    drawn.extend(projection.gaps.iter().filter_map(|gap| {
        let gap = map.gap(Cow::Borrowed(gap))?;
        Some(format!("gap {} {} {}", q(gap.x0), q(gap.x1), gap.reason))
    }));
    drawn.extend(projection.liquidity_events.iter().filter_map(|event| {
        Some(format!(
            "event {} {}",
            event.event_id,
            q(map.point(event.x)?)
        ))
    }));
    for path in map.carried_paths(&projection.bbo_lines).iter() {
        for pair in path.points.windows(2) {
            let (a, b) = (
                [map.line_x(pair[0][0]), pair[0][1]],
                [map.line_x(pair[1][0]), pair[1][1]],
            );
            let (x0, x1) = (a[0].max(opening), b[0].max(opening));
            if x1 > x0 || (a[0] == b[0] && a[0] >= opening) {
                drawn.push(format!(
                    "bbo {:?} {} {} {} {} {}",
                    path.side,
                    path.carried,
                    q(x0),
                    q(x1),
                    q(a[1]),
                    q(b[1])
                ));
            }
        }
    }
    drawn.sort();
    drawn
}

#[test]
fn a_slid_frame_paints_what_a_build_at_its_edge_paints() {
    for averaging in [false, true] {
        for book in [Book::Busy, Book::Quiet] {
            let row = format!("averaging={averaging} book={book:?}");
            let mut session = recorded(averaging);
            let mut twin = recorded(averaging);
            let mut first = request(&session, 0, session.bars.len(), 1);
            first.lane_now_ms = Some(session.latest_ms + UPDATE_LAG_MS);
            session
                .engine
                .project(&first, SettledAge::Due)
                .expect("a frame");
            twin.engine
                .project(&first, SettledAge::Due)
                .expect("a frame");
            let mut slides = session.engine.published().rebuilds.lane_slides;
            let mut compared = 0;
            run_clock(&mut session, book, |session, ask, slid| {
                // The twin takes the same history and builds every frame.
                if twin.latest_ms < session.latest_ms {
                    twin.latest_ms = session.latest_ms - DELTA_MS;
                    twin.delta();
                }
                if let Some(cache) = twin.engine.settled_cache.half.as_mut() {
                    cache.slide_base = None;
                }
                let built = twin
                    .engine
                    .project(ask, SettledAge::Recent)
                    .expect("a frame");
                let now_slides = session.engine.published().rebuilds.lane_slides;
                if now_slides == slides {
                    return;
                }
                slides = now_slides;
                compared += 1;
                let at = ask.lane_now_ms;
                assert_eq!(
                    built.projection.dropped_cells, 0,
                    "{row}: the lane fits its cap"
                );
                assert_eq!(
                    painted(slid, built.live_edge),
                    painted(&built, built.live_edge),
                    "{row} at {at:?}: the slid frame paints what the build does"
                );
            });
            assert!(
                compared > 10,
                "{row}: slid frames were compared: {compared}"
            );
        }
    }
}

/// A hidden pane has no clock. The picture built for it, painted seconds
/// later, still reaches NOW: its last book is carried there.
#[test]
fn a_tape_asked_without_a_clock_is_carried_to_now() {
    for averaging in [false, true] {
        let mut session = recorded(averaging);
        let mut ask = request(&session, 0, session.bars.len(), 1);
        ask.lane_now_ms = None;
        let answer = session.engine.project(&ask, SettledAge::Due);
        let frame = answer.expect("a frame");
        let projection = &frame.projection;
        let edge = frame.live_edge.map(|edge| LiveEdge {
            now_ms: edge.now_ms + WINDOW_MS / 3,
            ..edge
        });
        let map = MarketTransform::on_clock(projection, edge, frame.slot_count)
            .carrying_to_now(projection);
        let reach = (projection.cells.iter().filter_map(|cell| map.cell(cell)))
            .filter(|cell| cell.x1 > cell.x0)
            .map(|cell| cell.x1)
            .fold(0.0, f64::max);
        assert!(reach > 0.999, "averaging={averaging}: {reach}");
    }
}
