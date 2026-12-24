//! The book beside a tape panned into the past: the depth the history kept
//! for that stretch of market time, placed on the tape's own clock, and an
//! honest gap where none was recorded.
use super::*;
use crate::history::RestingSide;
use crate::projection::{BOOK_PENDING, PastHeat, PastTape, PlacedPastHeat};
use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookSnapshot};

const WINDOW_MS: i64 = 30_000;
const DOT_MS: i64 = 100;
const BOOK_STEP_MS: i64 = 1_000;
const GENERATION: u64 = 1;
const EPSILON: f64 = 1e-9;

/// A busy tape: one print every 170 ms for five minutes, walking a few
/// ticks around 100.
fn tape() -> Vec<Trade> {
    (0..1_800_u64)
        .map(|index| {
            let step = i64::try_from(index).unwrap();
            Trade {
                agg_id: index + 1,
                timestamp_ms: 1_000 + step * 170,
                price: Decimal::from(100 + (step * 7 % 11) - (step / 97 % 5)),
                quantity: Decimal::from(1 + step % 4),
                side: if step % 3 == 0 { Side::Sell } else { Side::Buy },
            }
        })
        .collect()
}

fn latest(trades: &[Trade]) -> i64 {
    trades.last().unwrap().timestamp_ms
}

/// The trader's WIN layout: the map off on the candles, on on the tape.
fn config(retention_ms: i64) -> HeatmapConfig {
    HeatmapConfig {
        show_depth: false,
        show_aggressions: true,
        retention_ms,
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: true,
            window: crate::LaneWindow::Fixed { ms: WINDOW_MS },
            ..Default::default()
        },
        volume_dots: crate::config::VolumeDotStyle {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The book's clock: the next update id and the next tick.
struct BookClock {
    update_id: u64,
    book_ms: i64,
}

/// Record `trades`, the book's clock ticking every second between them.
fn record(engine: &mut BookEngine, clock: &mut BookClock, trades: &[Trade]) {
    for trade in trades {
        while clock.book_ms <= trade.timestamp_ms {
            update(engine, clock, Vec::new());
        }
        engine.record_trade(trade);
    }
}

/// One book tick, changing `bids`.
fn update(engine: &mut BookEngine, clock: &mut BookClock, bids: Vec<BookLevel>) {
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        event_time_ms: clock.book_ms,
        delta: BookDelta::new(clock.update_id, clock.update_id, bids, Vec::new()),
    });
    clock.update_id += 1;
    clock.book_ms += BOOK_STEP_MS;
}

/// A recorded session: a bid wall at 95 and an ask wall at 108 standing the
/// whole time, the book's clock ticking every second between the prints.
fn engine(trades: &[Trade], retention_ms: i64) -> BookEngine {
    session(trades, retention_ms).0
}

fn session(trades: &[Trade], retention_ms: i64) -> (BookEngine, BookClock) {
    session_with(trades, config(retention_ms))
}

fn session_with(trades: &[Trade], config: HeatmapConfig) -> (BookEngine, BookClock) {
    let mut engine = BookEngine::new("WINV26");
    engine.set_enabled(true, GENERATION);
    engine.apply_visual_config(config);
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        observed_at_ms: 999,
        effective_at_ms: 999,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(95), Decimal::from(50)).unwrap()],
            vec![BookLevel::new(Decimal::from(108), Decimal::from(40)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 10,
            },
        ),
    });
    let mut clock = BookClock {
        update_id: 11,
        book_ms: BOOK_STEP_MS,
    };
    record(&mut engine, &mut clock, trades);
    (engine, clock)
}

fn request(trades: &[Trade]) -> ProjectionRequest {
    let now = latest(trades);
    let mut bar = Bar::opened_by(&trades[0]);
    bar.close_time = now;
    ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: Vec::new(),
        partial: Some(bar),
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(6_000),
        lane_now_ms: Some(now),
        lane_end_cap_ms: None,
        price_range: (90.0, 115.0),
        dot_zoom: Some(DotZoom {
            native_tape: true,
            tape_window_ms: DOT_MS,
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: vec![(1_000, now)],
            tape_lead_share: 0.0,
        }),
    }
}

/// Pan the tape to `end_ms`, and return the past tape and the frame's slots.
fn panned(engine: &mut BookEngine, trades: &[Trade], end_ms: i64) -> (Arc<PastTape>, usize) {
    engine.set_tape_end(Some(end_ms));
    let frame = engine
        .project(&request(trades), SettledAge::Due)
        .expect("the tape projects");
    let past = engine
        .published()
        .past_tape
        .expect("a past window was asked for");
    (past, frame.slot_count)
}

/// Where the lane opens on a frame of `slots` regions.
fn lane_from(slots: usize) -> f64 {
    (slots as f64 - 1.0) / slots as f64
}

/// The bands of one side.
fn side(heat: &HeatmapProjection, side: RestingSide) -> Vec<&crate::projection::HeatmapCell> {
    heat.cells.iter().filter(|cell| cell.side == side).collect()
}

/// Trader 2026-10-07, WIN: dragging the tape into the past took the heatmap
/// bands off it and left the bubbles alone on black. The history still held
/// the book for that stretch; the past tape just never drew it.
#[test]
fn a_tape_panned_into_the_past_keeps_the_book_it_stood_beside() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 4 * WINDOW_MS - 1_234;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let heat = past.heat.placed(end_ms, past.window_ms, slots);
    let lane = lane_from(slots);

    assert!(
        heat.cells
            .iter()
            .all(|cell| cell.x0 >= lane - EPSILON && cell.x1 <= 1.0 + EPSILON),
        "every band sits on the tape, none on the candles"
    );
    for wall in [RestingSide::Bid, RestingSide::Ask] {
        let cells = side(&heat, wall);
        assert!(!cells.is_empty(), "the {wall:?} wall is drawn");
        let from = cells
            .iter()
            .map(|cell| cell.x0)
            .fold(f64::INFINITY, f64::min);
        let to = cells
            .iter()
            .map(|cell| cell.x1)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (from - lane).abs() < EPSILON && (to - 1.0).abs() < EPSILON,
            "the {wall:?} wall stood the whole visible window: {from}..{to}"
        );
        assert!(cells.iter().all(|cell| cell.intensity > 0.0));
    }
    assert!(heat.gaps.is_empty(), "the book was recorded the whole time");
}

/// The tape's clock moving one second moves every band one second's share
/// of the lane to the left: the bands ride with the prints, never with the
/// frame.
#[test]
fn past_bands_follow_the_tape_clock() {
    let trades = tape();
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    // A level that stood five seconds in the middle of the held window.
    let split = trades
        .iter()
        .position(|trade| trade.timestamp_ms > end_ms - WINDOW_MS / 2)
        .unwrap();
    let (head, tail) = trades.split_at(split);
    let (mut engine, mut clock) = session(head, crate::config::DEFAULT_RETENTION_MS);
    let level =
        |quantity: i64| vec![BookLevel::new(Decimal::from(97), Decimal::from(quantity)).unwrap()];
    update(&mut engine, &mut clock, level(20));
    record(&mut engine, &mut clock, &tail[..30]);
    update(&mut engine, &mut clock, level(0));
    record(&mut engine, &mut clock, &tail[30..]);

    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let (lane, width) = (lane_from(slots), 1.0 / slots as f64);
    let first = past.heat.placed(end_ms, past.window_ms, slots);
    assert_eq!(
        first,
        past.heat.placed(end_ms, past.window_ms, slots),
        "placing is a pure function of the clock"
    );
    let shifted = past.heat.placed(end_ms + 1_000, past.window_ms, slots);
    let shift = 1_000.0 / past.window_ms as f64 * width;

    let brief = |heat: &HeatmapProjection| -> Vec<(f64, f64)> {
        heat.cells
            .iter()
            .filter(|cell| cell.quantity == Decimal::from(20))
            .map(|cell| (cell.x0, cell.x1))
            .collect()
    };
    let (before, after) = (brief(&first), brief(&shifted));
    assert_eq!(before.len(), 1, "the brief level is one band: {before:?}");
    assert!(
        before[0].0 > lane + shift && before[0].1 < 1.0,
        "inside the window"
    );
    assert_eq!(after.len(), 1);
    assert!(
        (after[0].0 - (before[0].0 - shift)).abs() < EPSILON
            && (after[0].1 - (before[0].1 - shift)).abs() < EPSILON,
        "one second of the clock moves the band one second's share of the lane:          {before:?} -> {after:?}, by {shift}"
    );
    assert!(
        shifted
            .cells
            .iter()
            .all(|cell| cell.x0 >= lane - EPSILON && cell.x1 <= 1.0 + EPSILON),
        "a moved clock still clips to the tape"
    );
}

/// The past is coloured on the book scale when read, and held: the live book
/// growing a wall far bigger than anything in the held window neither dims
/// the past bands nor makes the engine read them again.
#[test]
fn a_held_past_keeps_its_own_scale_and_reads_its_book_once() {
    let trades = tape();
    let (head, tail) = trades.split_at(1_200);
    let (mut engine, mut clock) = session(head, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(head) - 3 * WINDOW_MS;
    let (before, slots) = panned(&mut engine, head, end_ms);

    record(&mut engine, &mut clock, &tail[..300]);
    update(
        &mut engine,
        &mut clock,
        vec![BookLevel::new(Decimal::from(95), Decimal::from(5_000)).unwrap()],
    );
    record(&mut engine, &mut clock, &tail[300..]);
    let (after, _) = panned(&mut engine, head, end_ms);

    let rows = engine.settled_cache.rows.map(|rows| rows.window());
    assert_eq!(
        Some(Some(after.heat.prices)),
        rows,
        "the held book is read on the price rows, as the live half is"
    );
    assert!(
        Arc::ptr_eq(&before.heat, &after.heat),
        "nothing the held window was read from changed, so nothing is read again"
    );
    let heat = after.heat.placed(end_ms, after.window_ms, slots);
    let bid = side(&heat, RestingSide::Bid);
    assert!(!bid.is_empty());
    // Colour reads the book scale measured when the window was read, not
    // the held window's own strongest wall: it is kept, never dimmed by the
    // wall that grew since.
    let held = before.heat.placed(end_ms, before.window_ms, slots);
    assert_eq!(
        bid.iter().map(|cell| cell.intensity).collect::<Vec<_>>(),
        side(&held, RestingSide::Bid)
            .iter()
            .map(|cell| cell.intensity)
            .collect::<Vec<_>>(),
        "the held wall keeps the colour it was read with"
    );

    // Its own inputs moving does read it again: a zoom in past the rows
    // held around the axis.
    engine.set_tape_end(Some(end_ms));
    let mut zoomed = request(head);
    zoomed.price_range = (96.0, 106.0);
    engine.project(&zoomed, SettledAge::Due).expect("projects");
    let rescaled = engine.published().past_tape.expect("still held");
    assert!(!Arc::ptr_eq(&before.heat, &rescaled.heat));
}

/// A drag outruns the blocks the engine published: the stretch of the window
/// they do not reach shows their edge bands carried, faint, never a pending
/// band. With no book ever read the whole held window is pending.
#[test]
fn a_drag_past_the_published_book_carries_its_edges() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let lane = lane_from(slots);
    let pending = |heat: &HeatmapProjection| -> Vec<(f64, f64)> {
        heat.gaps
            .iter()
            .filter(|gap| gap.reason == BOOK_PENDING)
            .map(|gap| (gap.x0, gap.x1))
            .collect()
    };
    assert!(
        pending(&past.heat.placed(end_ms, past.window_ms, slots)).is_empty(),
        "the published blocks cover the window they were read for"
    );

    let ahead = past.heat.until_ms + WINDOW_MS / 2;
    let outrun = past.heat.placed(ahead, past.window_ms, slots);
    assert!(pending(&outrun).is_empty(), "{:?}", outrun.gaps);
    let start = ahead - past.window_ms;
    let covered_to =
        lane + (past.heat.until_ms - start) as f64 / past.window_ms as f64 / slots as f64;
    let carried: Vec<_> = (outrun.cells.iter())
        .filter(|cell| cell.lead_span.is_none() && cell.x0 >= covered_to - EPSILON)
        .collect();
    assert!(
        !carried.is_empty(),
        "the outrun stretch shows the edge's bands"
    );
    assert!(
        carried
            .iter()
            .all(|cell| cell.carried && (cell.x1 - 1.0).abs() < EPSILON),
        "carried, faint, to the window's end"
    );

    // A hole in the record or a row cap leaves no band at an edge to carry:
    // the stretch past it is captioned, never bare.
    let mut holed = (*past.heat).clone();
    holed.cells.retain(|cell| cell.x0 > 0.01 && cell.x1 < 0.99);
    for (row, end_ms) in [
        ("after", ahead),
        ("before", past.heat.from_ms + WINDOW_MS / 2),
    ] {
        let beyond = holed.placed(end_ms, past.window_ms, slots);
        assert_eq!(pending(&beyond).len(), 1, "{row}: {:?}", beyond.gaps);
    }

    let mut placed = PlacedPastHeat::default();
    let unread = placed.place(
        None,
        (end_ms, past.window_ms, slots),
        past.heat.effective_grouping,
    );
    assert_eq!(pending(&unread.projection), vec![(lane, 1.0)]);
    assert!(unread.projection.cells.is_empty());
}

/// The painter and the cursor ask every UI frame, and a drag asks on a new
/// clock each time: the same book places its bands once, and a pan step
/// only moves them ([`HeldHeat::shift`]).
#[test]
fn a_drag_of_the_held_tape_places_no_band() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    assert!(!past.heat.cells.is_empty(), "the fixture reads a book");
    let grouping = past.heat.effective_grouping;
    let mut placed = PlacedPastHeat::default();
    let clock = (end_ms, past.window_ms, slots);
    let first = placed.place(Some(&past.heat), clock, grouping);
    let bands = placed.placed_cells();
    assert_eq!(bands, past.heat.cells.len() as u64);
    let again = placed.place(Some(&past.heat), clock, grouping);
    assert!(Arc::ptr_eq(&first.projection, &again.projection));
    for step in 1..=10 {
        let at = (end_ms - step * 1_000, past.window_ms, slots);
        let moved = placed.place(Some(&past.heat), at, grouping);
        assert!(
            Arc::ptr_eq(&first.projection.cells, &moved.projection.cells),
            "step {step} shares the bands"
        );
        assert_ne!(moved.transform, first.transform, "step {step} moves them");
    }
    assert_eq!(placed.placed_cells(), bands, "a drag places no band");

    let republished = Arc::new((*past.heat).clone());
    placed.place(Some(&republished), clock, grouping);
    assert_eq!(placed.placed_cells(), 2 * bands, "a new book places again");
}

/// A pan the worker has not read a book for yet keeps the last book's
/// bands, moved onto the new clock: never a blank lane while it reads.
#[test]
fn a_pan_with_no_book_yet_carries_the_last_bands() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let grouping = past.heat.effective_grouping;
    let mut placed = PlacedPastHeat::default();
    let first = placed.place(Some(&past.heat), (end_ms, past.window_ms, slots), grouping);
    let bands = placed.placed_cells();
    for step in 1..=10 {
        let at = (end_ms - step * 1_000, past.window_ms, slots);
        let moved = placed.place(None, at, grouping);
        assert!(
            Arc::ptr_eq(&first.projection.cells, &moved.projection.cells),
            "step {step} keeps the bands"
        );
        assert_ne!(moved.transform, first.transform, "step {step} moves them");
    }
    assert_eq!(placed.placed_cells(), bands, "carrying places no band");
    let regrouped = crate::grouping::EffectiveGrouping {
        multiple: grouping.multiple * 2,
        bucket_width: grouping.bucket_width * Decimal::from(2),
        ..grouping
    };
    let at = (end_ms - 10_000, past.window_ms, slots);
    let squeezed = placed.place(None, at, regrouped);
    assert!(
        Arc::ptr_eq(&first.projection.cells, &squeezed.projection.cells),
        "another grouping wears the bands drawn until its own are read"
    );
}

/// The held lane's stretches no read covers, as the painter places them now:
/// where bands are carried past a read.
fn unread_on_lane(held: &crate::projection::HeldHeat, lane: f64) -> Vec<(f64, f64)> {
    assert!(
        (held.projection.gaps.iter()).all(|gap| gap.reason != BOOK_PENDING),
        "never pending"
    );
    (held.projection.cells.iter())
        .filter(|cell| cell.carried)
        .filter_map(|cell| held.transform.cell(cell))
        .map(|cell| (cell.x0.max(lane), cell.x1.min(1.0)))
        .filter(|(x0, x1)| x1 - x0 > EPSILON)
        .collect()
}

/// Trader 2026-12-21, BTCUSDT: a drag flashed the held lane grey. The
/// worker re-reads the book on every move and replies for the end it heard
/// last, behind or ahead of the one painted: the bands the last book drew
/// there stay drawn, never "L2 loading", and the reply's own stay its own.
#[test]
fn a_reply_read_for_another_stretch_keeps_the_bands_drawn_beside_it() {
    let trades = tape();
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    for (row, reply_ms) in [
        ("behind", end_ms - WINDOW_MS / 2),
        ("ahead", end_ms + 2 * WINDOW_MS),
    ] {
        let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
        let (drawn, slots) = panned(&mut engine, &trades, end_ms);
        let (reply, _) = panned(&mut engine, &trades, reply_ms);
        let (grouping, lane) = (drawn.heat.effective_grouping, lane_from(slots));
        let clock = (end_ms, drawn.window_ms, slots);
        assert!(
            !unread_on_lane(
                &PlacedPastHeat::default().place(Some(&reply.heat), clock, grouping),
                lane
            )
            .is_empty(),
            "{row}: the reply alone leaves part of the window unread"
        );
        let mut placed = PlacedPastHeat::default();
        let before = placed.place(Some(&drawn.heat), clock, grouping);
        assert!(
            unread_on_lane(&before, lane).is_empty(),
            "{row}: drawn whole"
        );
        let after = placed.place(Some(&reply.heat), clock, grouping);
        assert_eq!(
            unread_on_lane(&after, lane),
            vec![],
            "{row}: nothing drawn turns unread"
        );
        assert!(
            after.projection.cells.len() > reply.heat.cells.len(),
            "{row}: the last book's bands stay beside the reply's"
        );
        let regrouped = crate::grouping::EffectiveGrouping {
            multiple: grouping.multiple * 2,
            ..grouping
        };
        let mut other = (*reply.heat).clone();
        other.effective_grouping = regrouped;
        let alone = placed.place(Some(&Arc::new(other)), clock, regrouped);
        assert!(
            !unread_on_lane(&alone, lane).is_empty(),
            "{row}: another grouping never wears the last book's bands"
        );
    }
}

/// The tape held at the live edge draws the same bands the live lane does:
/// one rule cuts both, so the two cannot drift apart.
#[test]
fn a_tape_held_at_the_edge_draws_the_live_lanes_bands() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    engine.set_tape_end(None);
    let live = engine
        .project(&request(&trades), SettledAge::Due)
        .expect("the tape projects");
    let lane = lane_from(live.slot_count);
    // Each row as the prices it spans: the live frame is built on rows past
    // the axis, the held book on the same rows.
    let rows = |window: PriceWindow,
                cells: &mut dyn Iterator<Item = &crate::projection::HeatmapCell>| {
        let (low, high) = (window.low.to_f64().unwrap(), window.high.to_f64().unwrap());
        let price = |y: f64| ((high - y * (high - low)) * 1e6).round() as i64;
        let mut rows: Vec<_> = cells
            .map(|cell| (cell.side, cell.price_bucket, price(cell.y0), price(cell.y1)))
            .collect();
        rows.sort();
        rows.dedup();
        rows
    };
    let live_rows = rows(
        live.projection.price_window.expect("a projected window"),
        &mut live
            .projection
            .cells
            .iter()
            .filter(|cell| cell.x0 >= lane - EPSILON),
    );
    let end_ms = latest(&trades);
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let held = past.heat.placed(end_ms, past.window_ms, slots);
    assert!(!live_rows.is_empty());
    assert_eq!(rows(past.heat.prices, &mut held.cells.iter()), live_rows);
}

/// Before the retained book there is nothing to draw, and the tape says the
/// book there was evicted instead of reading as an empty book.
#[test]
fn a_past_tape_before_the_retained_book_says_so() {
    let trades = tape();
    let retention_ms = 3 * WINDOW_MS;
    let mut engine = engine(&trades, retention_ms);
    // Half the window before the retained book, half after it.
    let retained_from = engine
        .history
        .retention_start_ms()
        .expect("the book was recorded");
    let end_ms = retained_from + WINDOW_MS / 2;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let heat = past.heat.placed(end_ms, past.window_ms, slots);
    let lane = lane_from(slots);
    let middle = f64::midpoint(lane, 1.0);

    let gap = heat
        .gaps
        .iter()
        .find(|gap| gap.reason == crate::projection::HISTORY_EVICTED)
        .expect("the evicted stretch is labelled");
    assert!((gap.x0 - lane).abs() < EPSILON, "from where the tape opens");
    assert!(
        (gap.x1 - middle).abs() < 0.03,
        "to where the retained book begins: {}",
        gap.x1
    );
    assert!(
        heat.cells.iter().all(|cell| cell.x0 >= gap.x1 - EPSILON),
        "and no band is invented before it"
    );
    assert!(!heat.cells.is_empty(), "the retained half is drawn");
}

/// Trader 2026-10-07: the tape alone with volume dots off, held in the past,
/// read "L2 loading" forever: the past was projected only for volume dots.
/// The held book belongs to the tape, dots or not.
#[test]
fn a_held_tape_without_volume_dots_still_draws_its_book() {
    let trades = tape();
    let mut tape_only = config(crate::config::DEFAULT_RETENTION_MS);
    tape_only.live_lane.tape_only = true;
    tape_only.volume_dots.enabled = false;
    assert!(tape_only.native_tape());
    let (mut engine, _) = session_with(&trades, tape_only);
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let heat = PlacedPastHeat::default().place(
        Some(&past.heat),
        (end_ms, past.window_ms, slots),
        past.heat.effective_grouping,
    );
    let heat = &heat.projection;
    assert!(
        heat.gaps.iter().all(|gap| gap.reason != BOOK_PENDING),
        "the book was read, not left pending: {:?}",
        heat.gaps
    );
    for wall in [RestingSide::Bid, RestingSide::Ask] {
        assert!(!side(heat, wall).is_empty(), "the {wall:?} wall is drawn");
    }
}

/// A tape held near now reads its book again as the book arrives, a resync
/// interrupts it, its rows move or retention cuts into it: each time out of
/// the sealed chunks, the book a read from the history alone gives.
#[test]
fn a_held_book_read_again_is_the_book_read_from_scratch() {
    let trades = tape();
    let (head, _) = trades.split_at(1_200);
    let level = |price: i64, quantity: i64| {
        BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
    };
    // The newest book once the two deltas below are recorded; a retention
    // that keeps the walls' start, 999, by the book's clock alone.
    let book_ms = session(head, crate::config::DEFAULT_RETENTION_MS).1.book_ms + 2 * BOOK_STEP_MS;
    let to_the_walls = book_ms - 999;
    for (action, cap) in [
        ("a delta", None),
        ("a delta past the cell cap", Some(8)),
        ("a resync", None),
        ("another price axis inside the rows", None),
        ("price rows opened again", None),
        ("a print ahead of the book", None),
        ("retention inside the window", None),
    ] {
        let retention_ms = match action {
            "a print ahead of the book" => to_the_walls,
            "retention inside the window" => WINDOW_MS / 2,
            _ => crate::config::DEFAULT_RETENTION_MS,
        };
        let mut config = config(retention_ms);
        config.max_visible_cells = cap.unwrap_or(config.max_visible_cells);
        let (mut engine, mut clock) = session_with(head, config);
        let end_ms = latest(head);
        panned(&mut engine, head, end_ms);
        let mut ask = request(head);
        match action {
            "a resync" => engine.handle_depth_event(DepthEvent::Snapshot {
                symbol: "WINV26".to_owned(),
                generation: GENERATION + 1,
                observed_at_ms: clock.book_ms,
                effective_at_ms: clock.book_ms,
                price_step: Some(Decimal::ONE),
                snapshot: BookSnapshot::new(
                    clock.update_id,
                    vec![level(96, 30)],
                    vec![level(108, 40)],
                    BookCoverage::Limited {
                        levels_per_side: 10,
                    },
                ),
            }),
            "another price axis inside the rows" => ask.price_range = (92.0, 112.0),
            "price rows opened again" => ask.price_range = (40.0, 160.0),
            "a print ahead of the book" => engine.record_trade(&Trade {
                agg_id: 10_000,
                timestamp_ms: book_ms + 2 * BOOK_STEP_MS,
                price: Decimal::from(101),
                quantity: Decimal::ONE,
                side: Side::Buy,
            }),
            _ => {}
        }
        clock.book_ms += BOOK_STEP_MS;
        update(&mut engine, &mut clock, vec![level(97, 20)]);
        update(&mut engine, &mut clock, vec![level(97, 0), level(95, 70)]);
        engine.set_tape_end(Some(end_ms));
        engine.project(&ask, SettledAge::Due).expect("projects");

        let past = engine.published().past_tape.expect("still held");
        let heat = &past.heat;
        assert_eq!(
            **heat,
            from_scratch(&engine, &past),
            "{action}: the book a read from scratch gives"
        );
        // A resync's generation refuses the old one's deltas.
        assert!(
            action == "a resync"
                || cap.is_some()
                || heat
                    .cells
                    .iter()
                    .any(|cell| cell.price_bucket == Decimal::from(97)),
            "{action}: the book since the last read is drawn"
        );
    }
}

/// `past`'s book read from `engine`'s history alone, with no kept chunk.
fn from_scratch(engine: &BookEngine, past: &PastTape) -> PastHeat {
    let heat = &past.heat;
    crate::projection::project_past_heat(
        &engine.history,
        (past.from_ms, past.until_ms),
        (heat.lead_ms, heat.lead_capped),
        past.window_ms,
        heat.prices,
        heat.effective_grouping,
    )
}

/// A chunk of the book is sealed once: holding the tape the live lane drew,
/// live ticks while it is held, and dragging it back over what was read and
/// forward again build no tile a second time.
#[test]
fn a_tick_or_a_drag_over_read_time_builds_no_tile() {
    let trades = tape();
    let (head, tail) = trades.split_at(1_500);
    let (mut engine, mut clock) = session(head, crate::config::DEFAULT_RETENTION_MS);
    let built = |engine: &BookEngine| engine.published().rebuilds.tape_tiles_built;
    let end_ms = latest(head);
    let steps = || (0..=20).map(|step| end_ms - step * 7_000);
    // Every stretch read once, live first.
    engine.set_tape_end(None);
    engine
        .project(&request(head), SettledAge::Due)
        .expect("the tape projects");
    let live = built(&engine);
    assert!(live > 0, "the live lane seals chunks");
    panned(&mut engine, head, end_ms);
    let chunk_ms = 30_000;
    // The blocks reach at most a window and the grid before the lane.
    assert!(
        built(&engine) - live <= 1 + (2 * WINDOW_MS / chunk_ms) as u64,
        "the hold reads the live lane's chunks"
    );
    for at in steps() {
        panned(&mut engine, head, at);
    }
    let read = built(&engine);
    for at in steps().chain(steps().collect::<Vec<_>>().into_iter().rev()) {
        panned(&mut engine, head, at);
        assert_eq!(built(&engine), read, "a drag to {at} built a tile again");
    }
    // Live ticks, the tape held: only a chunk the book passes is sealed.
    let sealed = |clock: &BookClock| (clock.book_ms - BOOK_STEP_MS).div_euclid(chunk_ms);
    let (mut last, mut chunk) = (read, sealed(&clock));
    for trade in &tail[..200] {
        record(&mut engine, &mut clock, std::slice::from_ref(trade));
        panned(&mut engine, head, end_ms);
        let (now, passed) = (built(&engine), sealed(&clock) - chunk);
        assert!(
            now - last <= passed as u64,
            "a tick built {} tiles, {passed} chunks passed",
            now - last
        );
        (last, chunk) = (now, sealed(&clock));
    }
    engine.reset_for_symbol("OTHER");
    let left = engine.view.lane_fold.tiles.built();
    assert_eq!(left, 0, "another market starts with no chunk drawn");
}

/// A truncation before the held window can drop the heat scale a drawn band
/// began on: its chunk is sealed, so it keeps the colour it was drawn with.
#[test]
fn a_truncation_before_the_held_window_recolours_nothing_drawn() {
    // The looks whose cuts read the level above the lowest band.
    use crate::config::HeatColours;
    for colours in [HeatColours::Colourful, HeatColours::Classic] {
        a_truncation_recolours_nothing(colours);
    }
}

fn a_truncation_recolours_nothing(colours: crate::config::HeatColours) {
    let level = |price: i64, quantity: i64| {
        BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
    };
    let trades = &tape()[..350];
    let retention_ms = 45_000;
    let config = HeatmapConfig {
        heat_profile: colours.profile(),
        ..config(retention_ms)
    };
    let (mut engine, mut clock) = session_with(&[], config);
    // A level dated on the opening scale, then a wall that moves the scale
    // on, and the level leaving inside the window held below.
    update(&mut engine, &mut clock, vec![level(94, 45)]);
    while clock.book_ms < 20_000 {
        update(&mut engine, &mut clock, Vec::new());
    }
    update(&mut engine, &mut clock, vec![level(96, 5_000)]);
    while clock.book_ms < 50_000 {
        update(&mut engine, &mut clock, Vec::new());
    }
    update(&mut engine, &mut clock, vec![level(94, 0)]);
    record(&mut engine, &mut clock, trades);
    let band = |past: &PastTape| {
        (past.heat.cells.iter())
            .find(|cell| cell.price_bucket == Decimal::from(94))
            .map(|cell| cell.intensity)
            .expect("the level that left is drawn")
    };
    let end_ms = latest(trades);
    let (held, _) = panned(&mut engine, trades, end_ms);
    let opening = band(&held);

    // A print ahead of the book truncates the history just before the
    // window, past the opening scale's end.
    engine.record_trade(&Trade {
        agg_id: 10_000,
        timestamp_ms: held.from_ms - 1_000 + retention_ms,
        price: Decimal::from(101),
        quantity: Decimal::ONE,
        side: Side::Buy,
    });
    update(&mut engine, &mut clock, vec![level(97, 20)]);
    engine
        .project(&request(trades), SettledAge::Due)
        .expect("projects");

    let past = engine.published().past_tape.expect("still held");
    let of = |past: &PastTape, heat: &PastHeat| {
        (heat.cells.iter())
            .find(|cell| cell.price_bucket == Decimal::from(94))
            .map(|cell| cell.intensity)
            .unwrap_or_else(|| panic!("no level over {}", past.from_ms))
    };
    assert_ne!(
        of(&past, &from_scratch(&engine, &past)),
        opening,
        "the history no longer holds the scale the level began on"
    );
    assert_eq!(band(&past), opening, "the level drawn keeps its colour");
}

/// Every band seen on more than one step keeps the colour it was first
/// drawn with: past heat never changes colour once drawn.
fn assert_colours_kept<'a>(
    steps: impl Iterator<Item = (i64, &'a [crate::projection::HeatmapCell])>,
) {
    use crate::projection::tests::heat_colour_tests::colour_by_band;
    let mut seen = std::collections::BTreeMap::new();
    let mut compared = 0;
    for (step, cells) in steps {
        for (band, colour) in colour_by_band(cells) {
            let first = *seen.entry(band).or_insert(colour);
            assert_eq!(first, colour, "{band:?} recoloured at step {step}");
            compared += 1;
        }
    }
    assert!(compared > 10, "the fixture compares bands: {compared}");
}

/// A held tape dragged ten steps into the past re-reads its book, never its
/// colours.
#[test]
fn a_held_band_keeps_its_colour_across_a_ten_step_pan() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 2 * WINDOW_MS;
    let pasts: Vec<_> = (0..10)
        .map(|step| panned(&mut engine, &trades, end_ms - step * 3_000).0)
        .collect();
    assert_colours_kept(
        pasts
            .iter()
            .enumerate()
            .map(|(step, past)| (step as i64, past.heat.cells.as_slice())),
    );
}

/// The live lane sliding ten steps on its clock keeps every band's colour.
#[test]
fn a_lane_band_keeps_its_colour_across_a_ten_step_slide() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    engine.set_tape_end(None);
    let now = latest(&trades);
    let frames: Vec<_> = (0..10)
        .map(|step| {
            let mut ask = request(&trades);
            ask.lane_now_ms = Some(now - 9_000 + step * 1_000);
            engine
                .project(&ask, SettledAge::Due)
                .expect("the tape projects")
        })
        .collect();
    assert_colours_kept(
        frames
            .iter()
            .enumerate()
            .map(|(step, frame)| (step as i64, frame.projection.cells.as_slice())),
    );
}

/// Trader 2026-12-21: leaving live blanked the tape's book for seconds while
/// the worker read the past. The lane's bands carry onto the held tape: on
/// the switch frame each lands where the live lane drew it, in its colour,
/// and a pan with no book read yet moves them, the stretch they never
/// covered showing their edge carried, never pending.
#[test]
fn the_tape_held_out_of_live_keeps_the_live_lanes_bands() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    engine.set_tape_end(None);
    let live = engine
        .project(&request(&trades), SettledAge::Due)
        .expect("the tape projects");
    let (slots, lane) = (live.slot_count, lane_from(live.slot_count));
    let (from_ms, until_ms) = live.projection.lane_ms.expect("a lane clock");
    let window_ms = until_ms - from_ms;
    let seed = PastHeat::from_live_lane(&live.projection, slots).expect("a lane to carry");
    let grouping = live.projection.effective_grouping;
    let mut placed = PlacedPastHeat::default();
    placed.seed(seed);
    let drawn = |held: &crate::projection::HeldHeat| -> Vec<crate::projection::HeatmapCell> {
        (held.projection.cells.iter())
            .filter_map(|cell| held.transform.cell(cell).map(std::borrow::Cow::into_owned))
            .filter(|cell| cell.x1 > cell.x0)
            .collect()
    };
    let switch = placed.place(None, (until_ms, window_ms, slots), grouping);
    let lane_cells: Vec<_> = (live.projection.cells.iter())
        .filter(|cell| cell.lead_span.is_none() && cell.x0 >= lane - EPSILON && cell.x1 > cell.x0)
        .cloned()
        .collect();
    assert!(
        lane_cells.len() >= 2,
        "the fixture draws both walls on the lane"
    );
    let mut on_switch = drawn(&switch);
    let key = |cell: &crate::projection::HeatmapCell| {
        (
            (cell.x0 * 1e6).round() as i64,
            cell.price_bucket,
            cell.side == RestingSide::Bid,
        )
    };
    on_switch.sort_by_key(key);
    let mut expected = lane_cells.clone();
    expected.sort_by_key(key);
    assert_eq!(on_switch.len(), expected.len(), "every band carries");
    for (held, live) in on_switch.iter().zip(&expected) {
        assert!((held.x0 - live.x0).abs() < 1e-6 && (held.x1 - live.x1).abs() < 1e-6);
        assert_eq!(
            (held.intensity.to_bits(), held.alpha.to_bits()),
            (live.intensity.to_bits(), live.alpha.to_bits())
        );
    }
    // The best bid and ask lines carry with them.
    let (was, now) = (&live.projection.bbo_lines, &switch.projection.bbo_lines);
    assert!(!was.is_empty(), "the live lane draws its lines");
    assert_eq!(now.len(), was.len(), "every line carries");
    for (now, was) in now.iter().zip(was.iter()) {
        assert_eq!((now.side, now.carried), (was.side, was.carried));
        assert_eq!(now.points.len(), was.points.len());
        for (now, was) in now.points.iter().zip(&was.points) {
            let x = switch.transform.line_x(now[0]);
            assert!((x - was[0]).abs() < 1e-3 && (now[1] - was[1]).abs() < 1e-6);
        }
    }
    let pan_ms = window_ms / 3;
    let panned = placed.place(None, (until_ms - pan_ms, window_ms, slots), grouping);
    assert!(!drawn(&panned).is_empty(), "a pan keeps the bands");
    let pending: f64 = (panned.projection.gaps.iter())
        .filter(|gap| gap.reason == BOOK_PENDING)
        .filter_map(|gap| panned.transform.gap(std::borrow::Cow::Borrowed(gap)))
        .map(|gap| (gap.x1.min(1.0) - gap.x0.max(lane)).max(0.0))
        .sum();
    assert!(pending < 1e-9, "nothing pending: {pending}");
    let opened = lane + (1.0 - lane) * pan_ms as f64 / window_ms as f64;
    assert!(
        drawn(&panned)
            .iter()
            .any(|cell| cell.carried && cell.x0 <= lane + 1e-6 && cell.x1 >= opened - 1e-6),
        "the stretch never read shows the lane's edge carried"
    );
}

/// A read landing where the held lane carried bands, or on other rows,
/// crossfades in: the bands it replaces fade by frame and are gone after
/// [`HELD_CROSSFADE_FRAMES`](crate::projection::HELD_CROSSFADE_FRAMES). A read
/// of the same stretch and rows replaces nothing drawn, so none fade.
#[test]
fn a_read_over_other_bands_crossfades_in() {
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - 4 * WINDOW_MS;
    let (past, slots) = panned(&mut engine, &trades, end_ms);
    let grouping = past.heat.effective_grouping;
    let clock = (end_ms, past.window_ms, slots);
    let mut narrow = (*past.heat).clone();
    // Read from a quarter of its span on: the reply adds that quarter.
    let quarter = (narrow.until_ms - narrow.from_ms) / 4;
    narrow.from_ms += quarter;
    let mut coarse = (*past.heat).clone();
    coarse.effective_grouping.bucket_width *= rust_decimal::Decimal::TWO;
    for (row, before, fades, regrouped) in [
        ("the same read", (*past.heat).clone(), 0, false),
        (
            "a wider read",
            narrow,
            crate::projection::HELD_CROSSFADE_FRAMES,
            false,
        ),
        (
            "other rows",
            coarse,
            crate::projection::HELD_CROSSFADE_FRAMES,
            true,
        ),
    ] {
        let mut placed = PlacedPastHeat::default();
        let first = placed.place(Some(&Arc::new(before)), clock, grouping);
        assert!(
            first.fading.is_none(),
            "{row}: the first read replaces nothing"
        );
        let mut weights = Vec::new();
        for _ in 0..=crate::projection::HELD_CROSSFADE_FRAMES {
            let held = placed.place(Some(&past.heat), clock, grouping);
            if let Some(fading) = held.fading {
                assert_eq!(fading.regrouped, regrouped, "{row}");
                if !regrouped {
                    // Only the added stretch, once, whatever the price shown.
                    let cells = &fading.heat.projection.cells;
                    assert_eq!(cells.len(), 1, "{row}");
                    let added = cells[0].lead_span.expect("placed on the clock");
                    let expected = -(quarter as f64) / past.window_ms as f64;
                    assert!(
                        (added.0 - expected).abs() < 1e-9 && added.1.abs() < 1e-9,
                        "{row}: {added:?}, not from {expected}"
                    );
                    assert!(cells[0].y0 < 0.0 && cells[0].y1 > 1.0, "{row}");
                }
                weights.push(fading.weight);
            }
            placed.advance_frame();
        }
        assert_eq!(weights.len(), fades as usize, "{row}: {weights:?}");
        assert!(
            weights.windows(2).all(|pair| pair[1] < pair[0])
                && weights.iter().all(|weight| (0.0..1.0).contains(weight)),
            "{row}: {weights:?}"
        );
        assert!(!placed.fading(), "{row}: the fade ends");
    }
}

/// A colour switch keeps the held tape and the frame published, reads both
/// again in the new colours, and gives one level the same colour live and
/// held, in every look.
#[test]
fn a_colour_switch_repaints_live_and_held_alike_and_drops_neither() {
    use crate::config::HeatColours;
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let end_ms = latest(&trades) - WINDOW_MS / 2;
    let mut seen = Vec::new();
    for &colours in HeatColours::ALL {
        let mut look = engine.config.clone();
        look.heat_colours = Some(colours);
        look.heat_profile = colours.profile();
        let held = engine.view.held.is_some();
        engine.apply_visual_config(look);
        assert_eq!(engine.view.held.is_some(), held, "the held tape stays");
        assert_eq!(engine.last_frame.is_some(), held, "and the frame");

        let (past, slots) = panned(&mut engine, &trades, end_ms);
        let heat = past.heat.placed(end_ms, past.window_ms, slots);
        let live = engine
            .last_frame
            .clone()
            .expect("a frame")
            .projection
            .clone();
        for drawn in [&heat, &*live] {
            assert_eq!(drawn.heat_profile, Some(colours.profile()));
        }
        for wall in [RestingSide::Bid, RestingSide::Ask] {
            let ink = |heat: &HeatmapProjection| side(heat, wall)[0].intensity;
            assert_eq!(ink(&heat), ink(&live), "{colours:?} {wall:?}");
        }
        seen.push(past);
    }
    for pair in seen.windows(2) {
        assert!(!Arc::ptr_eq(&pair[0].heat, &pair[1].heat), "read again");
    }
}

/// A drag right after a colour switch finds every band the tape drew before
/// it read again in the new colours, never an edge carried over a stretch
/// already read.
#[test]
fn a_drag_after_a_colour_switch_carries_no_edge() {
    use crate::config::HeatColours;
    let trades = tape();
    let mut engine = engine(&trades, crate::config::DEFAULT_RETENTION_MS);
    let mut placed = PlacedPastHeat::default();
    let first = latest(&trades) - 5 * WINDOW_MS;
    let second = first + WINDOW_MS / 2;
    let mut drawn = None;
    for end_ms in [first, second] {
        let (past, slots) = panned(&mut engine, &trades, end_ms);
        let clock = (end_ms, past.window_ms, slots);
        placed.place(Some(&past.heat), clock, past.heat.effective_grouping);
        drawn = Some(past);
    }
    let drawn = drawn.expect("two reads");
    let mut look = engine.config.clone();
    look.heat_colours = Some(HeatColours::Colourful);
    look.heat_profile = HeatColours::Colourful.profile();
    engine.apply_visual_config(look);
    let (switched, slots) = panned(&mut engine, &trades, second);
    assert_ne!(drawn.heat.heat_profile, switched.heat.heat_profile);

    let grouping = switched.heat.effective_grouping;
    for end_ms in [second, second - WINDOW_MS, second + WINDOW_MS] {
        let clock = (end_ms, switched.window_ms, slots);
        let held = placed.place(Some(&switched.heat), clock, grouping);
        assert_eq!(unread_on_lane(&held, lane_from(slots)), vec![], "{end_ms}");
        let now = switched.heat.placed(end_ms, switched.window_ms, slots);
        assert!(!now.cells.is_empty());
        assert!(
            now.cells
                .iter()
                .all(|cell| !cell.carried || cell.lead_span.is_some()),
            "{end_ms}: an edge is carried over the window"
        );
    }
    let (next, _) = panned(&mut engine, &trades, second - 3 * WINDOW_MS);
    let span = |heat: &PastHeat| heat.until_ms - heat.from_ms;
    assert!(
        span(&next.heat) < span(&switched.heat),
        "only the first read"
    );
}

/// A held tape read past its blocks after a colour switch ends inside the
/// recorded book, room beside live included, so the updates that follow read
/// nothing again and cut no crossfade short.
#[test]
fn a_book_read_in_new_colours_stays_while_the_market_goes_on() {
    use crate::config::HeatColours;
    let trades = tape();
    let (mut engine, mut clock) = session(&trades, crate::config::DEFAULT_RETENTION_MS);
    let mut ask = request(&trades);
    ask.dot_zoom
        .as_mut()
        .expect("a native tape")
        .tape_lead_share = 0.2;
    engine.set_tape_end(Some(latest(&trades) - 2 * WINDOW_MS));
    let read = |engine: &mut BookEngine| {
        engine.project(&ask, SettledAge::Due).expect("projects");
        let past = engine.published().past_tape;
        Arc::clone(&past.expect("a held tape").heat)
    };
    let before = read(&mut engine);
    let mut look = engine.config.clone();
    look.heat_colours = Some(HeatColours::Colourful);
    look.heat_profile = HeatColours::Colourful.profile();
    engine.apply_visual_config(look);
    let switched = read(&mut engine);
    assert!(switched.lead_ms > 0, "room beside live");
    assert!(switched.until_ms > before.until_ms, "read past its blocks");
    for _ in 0..4 {
        update(&mut engine, &mut clock, Vec::new());
        assert!(Arc::ptr_eq(&switched, &read(&mut engine)), "read again");
    }
}
