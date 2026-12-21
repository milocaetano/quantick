//! The native tape's clock runs on every frame between depth updates; a
//! request that moved only that clock slides the last live half
//! ([`super::project::slide::LANE_SLIDE_MAX_MS`]) instead of building one,
//! and the slid frame is the frame a build at its edge draws.
use super::*;
use std::borrow::Cow;

use crate::LiveEdge;
use crate::projection::MarketTransform;
use crate::tape_view::TapeEnd;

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

/// How far past the tape's clock a venue stamps its book: Binance stamps
/// depth on its own clock, ahead of the prints the tape's clock follows.
const AHEAD_MS: i64 = 40;

/// How the book moves while the clock runs.
#[derive(Clone, Copy, Debug)]
enum Book {
    /// An update every [`UPDATE_MS`].
    Busy,
    /// One update, then none: its carry expires and the slide's reach ends.
    Quiet,
    /// An update every [`UPDATE_MS`], stamped [`AHEAD_MS`] past the clock.
    Ahead,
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
            Book::Ahead => session.latest_ms - AHEAD_MS + UPDATE_MS <= now_ms,
            Book::Quiet => index == 0,
        };
        if due {
            // `delta` steps the book by its own interval; land it just behind
            // the clock, as an update reaches the worker. One at the clock's
            // very instant carries nothing yet, so the frame after it builds.
            let stamp_ms = match book {
                Book::Ahead => now_ms + AHEAD_MS,
                Book::Busy | Book::Quiet => now_ms - UPDATE_LAG_MS,
            };
            session.latest_ms = stamp_ms - DELTA_MS;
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
    let map = MarketTransform::on_clock(projection, edge, frame.slot_count)
        .carrying_to_now(projection, true);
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

/// The price rows `frame`'s book covers at `share` of its lane, painted as
/// the pane paints it ([`MarketTransform::carrying_to_now`]).
fn rows_at(frame: &VisibleOrderflow, share: f64) -> usize {
    let projection = &frame.projection;
    let map = MarketTransform::on_clock(projection, frame.live_edge, frame.slot_count)
        .carrying_to_now(projection, frame.current_book_live);
    let opening = (frame.slot_count - 1) as f64 / frame.slot_count as f64;
    let x = opening + share * (1.0 - opening);
    projection
        .cells
        .iter()
        .filter_map(|cell| map.cell(cell))
        .filter(|cell| cell.x0 <= x && cell.x1 > x)
        .count()
}

#[test]
fn an_idle_tape_paints_its_edge_columns_on_every_frame() {
    // A thousandth of the lane in from each edge: its first and last columns.
    const EDGES: [f64; 2] = [0.001, 0.999];
    for averaging in [false, true] {
        // The pane paints the frame the worker published last: the newest
        // one, or one a few frames behind the clock.
        for behind in [0, 3] {
            let row = format!("averaging={averaging} behind={behind}");
            let mut session = recorded(averaging);
            let mut published: Vec<Arc<VisibleOrderflow>> = Vec::new();
            let mut bare = Vec::new();
            run_clock(&mut session, Book::Ahead, |_, ask, answer| {
                published.push(Arc::clone(answer));
                let Some(at) = published.len().checked_sub(behind + 1) else {
                    return;
                };
                let frame = Arc::clone(&published[at]);
                let edge = frame
                    .live_edge
                    .map(|own| TapeEnd::Live.edge(own, ask.lane_now_ms, own.window_ms));
                let painted = frame.on_clock(edge);
                let middle = rows_at(&painted, 0.5);
                for share in EDGES {
                    let rows = rows_at(&painted, share);
                    if rows < middle {
                        bare.push((ask.lane_now_ms, share, rows, middle));
                    }
                }
            });
            assert!(
                bare.is_empty(),
                "{row}: (clock, edge, rows, middle rows) of frames with an edge column \
                 barer than the lane's middle: {bare:?}"
            );
        }
    }
}
