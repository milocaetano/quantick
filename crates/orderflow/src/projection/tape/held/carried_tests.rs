//! Carried dots move by market time and price, and a held tape projects
//! only once it stands still and asks for something new.
use super::*;
use crate::history::RestingSide;
use quantick_engine::Side;
use rust_decimal::Decimal;

const WINDOW_MS: i64 = 60_000;
const NOW_MS: i64 = 1_000_000;
const LEFT_X: f64 = 0.8;
const EPSILON: f64 = 1e-9;

/// A tape dot of one print at `at_ms` and `price`.
fn dot(agg_id: u64, at_ms: i64, price: i64) -> AggressionPrimitive {
    AggressionPrimitive {
        agg_id,
        agg_ids: vec![agg_id],
        generation: None,
        side: Side::Buy,
        consumed_side: RestingSide::Ask,
        quantity: Decimal::ONE,
        buy_share: 1.0,
        live: true,
        price_bucket: Decimal::from(price),
        price_span: Decimal::ONE,
        price: Decimal::from(price),
        trade_count: 1,
        first_timestamp_ms: at_ms,
        last_timestamp_ms: at_ms,
        timestamp_quantity: Decimal::from(at_ms),
        matched_quantity: Decimal::ZERO,
        buy_quantity: Decimal::ONE,
        matched_fraction: 0.0,
        liquidity_event_ids: Vec::new(),
        x: 0.0,
        y: prices(90, 110).y_unclamped(Decimal::from(price)).unwrap(),
        size: 0.5,
        folded_marks: 0,
    }
}

fn prices(low: i64, high: i64) -> PriceWindow {
    PriceWindow::new(Decimal::from(low), Decimal::from(high)).unwrap()
}

/// A dot every second over the window ending at `end_ms`, one print each,
/// placed as the projection would: on that clock and on prices 90 to 110.
fn carried(previous: Option<&CarriedTape>, end_ms: i64) -> CarriedTape {
    let marks = (0..60)
        .map(|step| {
            let at_ms = end_ms - WINDOW_MS + step * 1_000 + 500;
            dot(
                u64::try_from(at_ms).unwrap(),
                at_ms,
                95 + at_ms / 1_000 % 10,
            )
        })
        .collect();
    let frame = TapeDotFrame {
        marks,
        max_radius: 8.0,
        full_quantity: Decimal::ONE,
    };
    let frame = CarriedTape::new(
        Arc::new(frame),
        prices(90, 110),
        (end_ms - WINDOW_MS, end_ms),
        None,
    )
    .onto((end_ms, WINDOW_MS), prices(90, 110), LEFT_X, &[]);
    CarriedTape::new(
        Arc::new(frame),
        prices(90, 110),
        (end_ms - WINDOW_MS, end_ms),
        previous,
    )
}

fn by_id(frame: &TapeDotFrame) -> std::collections::BTreeMap<u64, &AggressionPrimitive> {
    frame.marks.iter().map(|mark| (mark.agg_id, mark)).collect()
}

/// A pan moves every dot by the time panned, and a new axis keeps each at
/// its price; sizes never change, and the candles' dots pass through.
#[test]
fn a_carried_dot_moves_by_its_market_time_and_keeps_its_price() {
    let tape = carried(None, NOW_MS);
    let at_rest = tape.onto((NOW_MS, WINDOW_MS), prices(90, 110), LEFT_X, &[]);
    let candle = AggressionPrimitive {
        live: false,
        x: 0.3,
        ..dot(999, 0, 100)
    };
    let pan_ms = 6_000;
    let moved = tape.onto(
        (NOW_MS - pan_ms, WINDOW_MS),
        prices(80, 120),
        LEFT_X,
        std::slice::from_ref(&candle),
    );
    let shift = (1.0 - LEFT_X) * pan_ms as f64 / WINDOW_MS as f64;
    let (before, after) = (by_id(&at_rest), by_id(&moved));
    assert_eq!(
        after.get(&999).map(|mark| mark.x),
        Some(0.3),
        "a candle dot passes through"
    );
    let mut compared = 0;
    for (id, mark) in &after {
        let Some(old) = before.get(id).filter(|_| mark.live) else {
            continue;
        };
        assert!(
            (mark.x - (old.x + shift)).abs() < EPSILON,
            "dot {id} moves by the pan"
        );
        let y = prices(80, 120).y_unclamped(mark.price).unwrap();
        assert!((mark.y - y).abs() < EPSILON, "dot {id} keeps its price");
        assert_eq!(mark.size, old.size, "dot {id} keeps its size");
        compared += 1;
    }
    assert!(compared > 40, "the pan keeps most dots: {compared}");
    assert!(
        moved.marks.iter().all(|mark| !mark.live || mark.x <= 1.0),
        "a dot panned past the edge leaves"
    );
}

/// A newer projection keeps the dots drawn beside it, within one span, so
/// panning back over them finds them.
#[test]
fn a_newer_projection_keeps_the_dots_drawn_beside_it() {
    let older = carried(None, NOW_MS);
    let newer = carried(Some(&older), NOW_MS - WINDOW_MS / 2);
    assert_eq!(newer.covered(), (NOW_MS - 3 * WINDOW_MS / 2, NOW_MS));
    let back = newer.onto((NOW_MS, WINDOW_MS), prices(90, 110), LEFT_X, &[]);
    let at_end = back
        .marks
        .iter()
        .filter(|mark| mark.live && mark.x > 0.9)
        .count();
    assert!(at_end > 20, "the newest stretch is still drawn: {at_end}");
    let mut cut = carried(None, NOW_MS - WINDOW_MS / 2);
    let shared = cut.frame.marks.first().unwrap().agg_ids[0];
    Arc::make_mut(&mut cut.frame).marks[0]
        .agg_ids
        .push(shared + WINDOW_MS as u64);
    let rebuilt = CarriedTape::new(
        Arc::clone(&cut.frame),
        prices(90, 110),
        cut.covered,
        Some(&older),
    );
    assert!(
        !rebuilt
            .frame
            .marks
            .iter()
            .skip(cut.frame.marks.len())
            .any(|mark| mark.agg_ids.contains(&(shared + WINDOW_MS as u64))),
        "a dot sharing prints with one drawn now is not kept twice"
    );
    let far = carried(Some(&newer), NOW_MS - 3 * WINDOW_MS);
    assert_eq!(
        far.covered(),
        (NOW_MS - 4 * WINDOW_MS, NOW_MS - 3 * WINDOW_MS),
        "dots a span away are let go"
    );
}

/// Held, a drag or zoom of forty frames projects nothing; the first still
/// frame projects once, and a live tick every frame after projects nothing
/// more. A new past tape, or time the dots do not cover, projects again.
#[test]
fn a_held_tape_projects_once_when_still_whatever_ticks() {
    let mut motion = MovingTape::default();
    let tape = carried(None, NOW_MS);
    let frame =
        |tape: &CarriedTape| Arc::new(tape.onto((NOW_MS, WINDOW_MS), prices(90, 110), LEFT_X, &[]));
    motion.open_frame((i64::MAX, WINDOW_MS, 5));
    motion.projected(frame(&tape), prices(90, 110), tape.covered(), None);
    let ask = |end: i64| Some((7, (end - WINDOW_MS, end)));
    let mut end = NOW_MS;
    for step in 0..40_i64 {
        end -= 500;
        let window = WINDOW_MS + (step % 4) * 1_000;
        motion.open_frame((end, window, 5));
        assert!(motion.moving(), "step {step} moves");
        assert!(
            motion
                .carry(true, ask(end), Some(prices(90, 110)))
                .is_some(),
            "step {step} carries"
        );
    }
    assert!(
        motion.carry(true, None, Some(prices(90, 110))).is_some(),
        "no past tape yet carries"
    );
    let projected = motion.projections();
    for gap in 1..TAPE_STILL_FRAMES {
        motion.open_frame((end, WINDOW_MS + 3_000, 5));
        assert!(
            motion.moving(),
            "a gap of {gap} frames between notches still moves"
        );
    }
    motion.open_frame((end, WINDOW_MS + 3_000, 5));
    assert!(!motion.moving(), "the tape at rest is still");
    assert!(
        motion
            .carry(true, ask(end), Some(prices(90, 110)))
            .is_none(),
        "the still frame projects"
    );
    let covered = (end - WINDOW_MS, end);
    motion.projected(frame(&tape), prices(90, 110), covered, Some(7));
    for tick in 0..20 {
        motion.open_frame((end, WINDOW_MS + 3_000, 5));
        assert!(
            motion
                .carry(true, ask(end), Some(prices(90, 110)))
                .is_some(),
            "tick {tick} carries"
        );
    }
    assert_eq!(
        motion.projections(),
        projected + 1,
        "one projection at rest"
    );
    assert!(
        motion
            .carry(true, ask(end), Some(prices(80, 120)))
            .is_none(),
        "a new axis projects"
    );
    assert!(
        motion
            .carry(true, Some((8, covered)), Some(prices(90, 110)))
            .is_none(),
        "a new past tape projects"
    );
    let later = Some((7, (end - WINDOW_MS, NOW_MS + 1_000)));
    assert!(
        motion.carry(true, later, Some(prices(90, 110))).is_none(),
        "time not covered projects"
    );
    motion.note_gesture(true);
    motion.open_frame((end, WINDOW_MS + 3_000, 5));
    assert!(motion.moving(), "a pointer held down keeps it moving");
    assert!(
        motion
            .carry(false, ask(end), Some(prices(90, 110)))
            .is_none(),
        "live never carries"
    );
}

/// A drag that outran the dots carried projects the reply that covers its
/// window without waiting to stand still, once per half window; a reply that
/// reaches less than half of the window waits.
#[test]
fn a_drag_past_the_carried_dots_projects_the_reply() {
    let mut motion = MovingTape::default();
    let tape = carried(None, NOW_MS);
    let frame = Arc::new(tape.onto((NOW_MS, WINDOW_MS), prices(90, 110), LEFT_X, &[]));
    motion.projected(Arc::clone(&frame), prices(90, 110), tape.covered(), None);
    let carries = |motion: &mut MovingTape, back: i64, reach: i64| {
        let end = NOW_MS - back;
        motion.open_frame((end, WINDOW_MS, 5));
        assert!(motion.moving());
        let ask = Some((7, (end - reach, end)));
        motion.carry(true, ask, Some(prices(90, 110))).is_some()
    };
    assert!(
        carries(&mut motion, 25_000, WINDOW_MS),
        "most dots still show"
    );
    assert!(
        !carries(&mut motion, 35_000, WINDOW_MS),
        "most left the window"
    );
    assert!(
        carries(&mut motion, 45_000, 20_000),
        "a sliver of a reply waits"
    );
    let end = NOW_MS - 50_000;
    motion.open_frame((end, WINDOW_MS, 5));
    motion.projected(frame, prices(90, 110), (end - WINDOW_MS, end), Some(7));
    assert!(
        carries(&mut motion, 70_000, WINDOW_MS),
        "the projection covers on"
    );
}
