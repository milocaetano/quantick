//! The live half a depth delta rebuilds over a ten-minute tape on the
//! full-depth book, as the application's worker builds it: the sealed tape's
//! marks left to its cells. The settled half stands, so each counted request
//! rebuilds only the live half, whose heap work is counted on the thread
//! doing it.
use super::*;
use quantick_engine::work_meter;

/// The tape's window: the longest the trader runs.
const WINDOW_MS: i64 = 600_000;
/// Deltas drawn after the first publication before any is counted.
const WARMUP_DELTAS: usize = 5;
/// Deltas counted.
const DELTAS: u64 = 30;
/// What one delta's live half may allocate. Calibrated at 17,271,369 bytes
/// in 27,079 allocations a delta (17,722,601 in 51,015 while the continued
/// tape cloned its copied marks as well as its cells), declared at about one
/// and a quarter times that: the clone of the marks crosses the allocations.
const DELTA_BYTES: u64 = 20 * 1_024 * 1_024;
const DELTA_ALLOCS: u64 = 34_000;

#[test]
fn a_depth_delta_rebuilds_the_live_half_within_its_budget() {
    let mut session = session(11, false, WINDOW_MS);
    session.engine.view.leaves_tape_marks = true;
    // Mid-bar, so no counted delta opens a bar and moves the seam.
    session.advance(BAR_MS / 3);
    let ask = request(&session, 0, session.bars.len(), 1);
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("the worker publishes");
    // The first passes seal the tape and its allocation.
    for _ in 0..WARMUP_DELTAS {
        session.delta();
        let ask = request(&session, 0, session.bars.len(), 1);
        session.engine.project(&ask, SettledAge::Recent);
    }
    let builds = session.engine.settled_builds();
    let continued = session.engine.published().rebuilds.tape_continued;
    let (mut bytes, mut allocs) = (0, 0);
    for delta in 1..=DELTAS {
        session.delta();
        let ask = request(&session, 0, session.bars.len(), 1);
        let before = work_meter::tally();
        session
            .engine
            .project(&ask, SettledAge::Recent)
            .expect("a frame");
        let work = work_meter::tally().since(before);
        assert_eq!(
            session.engine.published().rebuilds.tape_continued,
            continued + delta,
            "delta {delta} continues the sealed tape: {:?}",
            session.engine.published().rebuilds.tape_refolded
        );
        (bytes, allocs) = (bytes + work.alloc_bytes, allocs + work.allocs);
    }
    assert_eq!(
        session.engine.settled_builds(),
        builds,
        "only the live half is rebuilt"
    );
    let (bytes, allocs) = (bytes / DELTAS, allocs / DELTAS);
    println!("live half per delta: {bytes} bytes, {allocs} allocations");
    assert!(
        bytes <= DELTA_BYTES && allocs <= DELTA_ALLOCS,
        "a delta's live half allocated {bytes} bytes in {allocs} allocations, over \
         {DELTA_BYTES} bytes or {DELTA_ALLOCS}"
    );
}
