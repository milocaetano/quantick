//! The settled half under a native tape, whose book outside the bars it
//! does not draw: a build for new data reads what the bars hold and what
//! arrived, however much book is stored, and the reductions it hands the
//! live half are the ones a single sweep finds.
use super::settled_blocks_tests::{inside_open_bar, settled_against_cold};
use super::*;

/// A tape longer than every session here: it starts before every bar.
const TAPE_MS: i64 = 30 * 60_000;

/// Which bars a request shows under the tape.
#[derive(Clone, Copy, Debug)]
enum View {
    /// The newest two: the tape starts before the first.
    Newest,
    /// Two closed bars four back, the tape still drawn beside them.
    PannedBack,
    /// The session's second and third bars: dragged as far as it goes.
    FarBack,
}

fn view_request(session: &Session, view: View, revision: u64) -> ProjectionRequest {
    let bars = session.bars.len();
    match view {
        View::Newest => request(session, bars - 2, bars, revision),
        View::PannedBack => {
            let mut ask = request(session, bars - 6, bars - 4, revision);
            ask.lane = true;
            ask
        }
        View::FarBack => {
            let mut ask = request(session, 1, 3, revision);
            ask.lane = true;
            ask
        }
    }
}

fn runs_swept(session: &Session) -> u64 {
    session.engine.settled_cache.blocks.stats().runs_swept
}

/// Build the half, take one more delta and build it again for the new data;
/// returns the runs that second build read and its request.
fn rebuilt_for_new_data(session: &mut Session, view: View) -> (u64, ProjectionRequest) {
    inside_open_bar(session);
    let ask = view_request(session, view, 0);
    (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
    session.delta();
    let before = runs_swept(session);
    let ask = view_request(session, view, 1);
    (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
    (runs_swept(session) - before, ask)
}

#[test]
fn a_build_for_new_data_reads_the_bars_and_the_edge_only() {
    for view in [View::Newest, View::PannedBack] {
        for minutes in [8, 16] {
            let mut session = session(minutes, false, TAPE_MS);
            let (swept, ask) = rebuilt_for_new_data(&mut session, view);
            let history = &session.engine.history;
            let count = |from_ms: i64, to_ms: i64| {
                u64::try_from(history.runs_intersecting(from_ms, to_ms).count()).unwrap()
            };
            let bars = ask.closed.iter().chain(&ask.partial);
            let shown_to_ms = bars.map(|bar| bar.close_time).max().expect("bars") + 5_000;
            let on_bars = count(ask.closed[0].open_time - 1, shown_to_ms);
            let at_edge = count(session.latest_ms - 1_000, i64::MAX);
            let stored = history.archived_run_count();
            assert!(
                swept > 0 && swept <= on_bars + at_edge,
                "{view:?}, {minutes} min: read {swept} runs; the bars hold {on_bars}, the edge \
                 {at_edge}, the book {stored}"
            );
        }
    }
}

#[test]
fn new_data_keeps_the_closed_bars_tile() {
    let mut session = session(3, false, TAPE_MS);
    inside_open_bar(&mut session);
    let tiles = |session: &Session| {
        let half = session.engine.settled_cache.half.as_ref();
        Arc::clone(&half.expect("a settled half").settled.tiles)
    };
    let ask = view_request(&session, View::Newest, 0);
    (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
    let before = tiles(&session);
    assert!(!before.is_empty(), "the closed bar is drawn from its tile");
    session.delta();
    let ask = view_request(&session, View::Newest, 1);
    (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
    let after = tiles(&session);
    assert!(
        Arc::ptr_eq(&before[0].cells, &after[0].cells),
        "the closed bar's bands are the ones first built"
    );
}

/// The half kept across builds against the same half built cold, which
/// sweeps the handed reductions once: as the book grows, as the tape's
/// start moves on, as a cap evicts the front, and panned back.
#[test]
fn the_handed_reductions_are_the_ones_a_single_sweep_finds() {
    let mut capped = config(false, 90_000);
    capped.max_history_runs = 12_000;
    let rows = [
        ("a tape past the bars", config(false, TAPE_MS), View::Newest),
        ("a tape that rolls", config(false, 90_000), View::Newest),
        ("a capped book", capped, View::Newest),
        ("panned back", config(false, TAPE_MS), View::PannedBack),
    ];
    for (name, config, view) in rows {
        let mut session = session_with(8, config);
        let mut handed = 0;
        for step in 0..30 {
            session.advance(1_500);
            let ask = view_request(&session, view, step);
            let (settled, cold) = settled_against_cold(&mut session, &ask);
            assert_eq!(settled, cold, "{name}: build {step}");
            handed += settled.live_events.iter().count();
        }
        assert!(handed > 0, "{name}: reductions are handed over");
    }
}

/// `deltas` book changes near the touch with no print among them.
fn quiet(session: &mut Session, deltas: i64) {
    for _ in 0..deltas {
        session.latest_ms += DELTA_MS;
        let price = MID - session.random.below(40) * TICK;
        let quantity = 1 + session.random.below(300);
        session.engine.handle_depth_event(DepthEvent::Update {
            symbol: "WINZ26".to_owned(),
            generation: GENERATION,
            event_time_ms: session.latest_ms,
            delta: BookDelta::new(
                session.update_id,
                session.update_id,
                vec![level(price, quantity)],
                Vec::new(),
            ),
        });
        session.update_id += 1;
    }
}

/// A feed may stamp two book changes with one instant: the second, arriving
/// after a build already read that instant, still reaches the list.
#[test]
fn a_change_stamped_with_the_instant_already_read_is_handed_too() {
    let mut session = session_with(8, config(false, TAPE_MS));
    for step in 0..20 {
        session.latest_ms -= DELTA_MS;
        quiet(&mut session, 1);
        let ask = view_request(&session, View::Newest, step);
        let (settled, cold) = settled_against_cold(&mut session, &ask);
        assert_eq!(
            settled.live_events, cold.live_events,
            "step {step}: same instant"
        );
        session.advance(200);
        let ask = view_request(&session, View::Newest, 100 + step);
        let (settled, cold) = settled_against_cold(&mut session, &ask);
        assert_eq!(
            settled.live_events, cold.live_events,
            "step {step}: after it"
        );
    }
}

/// Random walks over what moves the list: new book, a quiet tape, a zoom,
/// a price-row change, a drag and a bar closing, under a run cap that
/// evicts all along, and a snapshot to end with (the fixture's deltas stay
/// on the first generation). After every step the handed reductions are
/// the cold build's.
#[test]
fn random_steps_keep_the_handed_reductions_a_single_sweeps() {
    for seed in 1..=4_u64 {
        let mut capped = config(false, if seed % 2 == 0 { TAPE_MS } else { 90_000 });
        capped.max_history_runs = 12_000;
        let mut session = session_with(8, capped);
        let mut random = Lcg(seed);
        let (near, wide) = (150.0, 400.0);
        let (mut view, mut centre, mut half_span) = (View::Newest, MID as f64, near);
        let mut handed = 0;
        for step in 0..40 {
            let name = match random.below(6) {
                0 => {
                    session.advance(300 + random.below(3_000));
                    "new book"
                }
                1 => {
                    quiet(&mut session, 20 + random.below(200));
                    "a quiet tape"
                }
                2 => {
                    half_span = if half_span == near { wide } else { near };
                    "a zoom"
                }
                3 => {
                    centre = (MID + random.below(2_000) - 1_000) as f64;
                    "a price-row change"
                }
                4 => {
                    view = match view {
                        View::Newest => View::PannedBack,
                        View::PannedBack => View::FarBack,
                        View::FarBack => View::Newest,
                    };
                    "a drag"
                }
                _ => {
                    session.advance(BAR_MS);
                    "a bar closing"
                }
            };
            let mut ask = view_request(&session, view, step);
            ask.price_range = (centre - half_span, centre + half_span);
            let (settled, cold) = settled_against_cold(&mut session, &ask);
            assert_eq!(
                (&settled.live_events, settled.live_events_through_ms),
                (&cold.live_events, cold.live_events_through_ms),
                "seed {seed}, step {step}: {name}"
            );
            handed += settled.live_events.iter().count();
        }
        assert!(handed > 0, "seed {seed}: reductions are handed over");
        session.engine.handle_depth_event(DepthEvent::Snapshot {
            symbol: "WINZ26".to_owned(),
            generation: GENERATION + 1,
            observed_at_ms: session.latest_ms,
            effective_at_ms: session.latest_ms,
            price_step: None,
            snapshot: BookSnapshot::new(
                session.update_id,
                vec![level(MID, 30)],
                vec![level(MID + TICK, 40)],
                BookCoverage::Full,
            ),
        });
        let ask = view_request(&session, View::Newest, 99);
        let (settled, cold) = settled_against_cold(&mut session, &ask);
        assert_eq!(
            settled.live_events, cold.live_events,
            "seed {seed}: a snapshot"
        );
    }
}

/// What a build for new data costs as the stored book grows, under a tape
/// that covers all of it. Prints one line a size and view; the settled
/// cost must stay flat.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn new_data_build_cost_by_stored_runs() {
    let mut config = config(false, 24 * 60 * 60_000);
    config.max_history_runs = 4_000_000;
    config.max_history_bytes = usize::MAX / 2;
    config.retention_ms = 48 * 60 * 60_000;
    let mut session = session_with(1, config);
    let mut costs = Vec::new();
    for target in [50_000, 500_000, 3_000_000] {
        while session.engine.history.archived_run_count() < target {
            session.advance(60_000);
        }
        let stored = session.engine.history.archived_run_count();
        for view in [View::Newest, View::PannedBack] {
            let (mut swept, mut settled_ms, mut live_ms) = (0, 0.0_f32, 0.0_f32);
            for _ in 0..20 {
                swept += rebuilt_for_new_data(&mut session, view).0;
                session.delta();
                let ask = view_request(&session, view, 2);
                (session.engine).project_timed(&ask, SettledAge::Due, Instant::now);
                settled_ms += session.engine.stats.projection_ms;
                live_ms += session.engine.stats.live_ms;
            }
            println!(
                "stored_runs={stored} view={view:?} runs_swept_per_build={} settled_ms={:.2} \
                 live_ms={:.2}",
                swept / 20,
                settled_ms / 20.0,
                live_ms / 20.0
            );
            costs.push(settled_ms / 20.0);
        }
        // A drag far into the past and back: what the periodic pass a
        // request can arrive behind costs there, and the request itself on
        // its first visit and on its return.
        let timed = |session: &mut Session, view: View, revision: u64| {
            let ask = view_request(session, view, revision);
            let before = session.engine.settled_cache.blocks.stats();
            let started = Instant::now();
            (session.engine.project(&ask, SettledAge::Due)).expect("a frame");
            let spent = millis(started.elapsed());
            let work = session.engine.settled_cache.blocks.stats().since(before);
            (spent, work.runs_swept, work.blocks_built)
        };
        let (first_ms, ..) = timed(&mut session, View::FarBack, 10);
        session.delta();
        let (wait_ms, ..) = timed(&mut session, View::FarBack, 11);
        timed(&mut session, View::Newest, 12);
        let (return_ms, runs, blocks) = timed(&mut session, View::FarBack, 13);
        let half = session.engine.settled_cache.half.as_ref().expect("a half");
        let handed = &half.settled.live_events;
        let bytes = handed.iter().count() * handed.iter().next().map_or(0, size_of_val);
        println!(
            "stored_runs={stored} drag: periodic_pass_ms={wait_ms:.1} first_visit_ms={first_ms:.1}              return_ms={return_ms:.1} return_runs_swept={runs} return_blocks_built={blocks}              handed_reductions_mb={:.1}",
            bytes as f64 / 1_048_576.0
        );
    }
    assert!(
        costs[4] <= costs[0] * 3.0 + 2.0 && costs[5] <= costs[1] * 3.0 + 2.0,
        "the settled cost grew with the stored book: {costs:?} ms"
    );
}
