//! A drag of the held native tape over a ten-minute window on the full-depth
//! book costs what the frame's shell costs, never what the window holds.
//!
//! Moving only the held end used to rebuild the live half (its key held the
//! end) and fold the held tape's blocks again, unless they lay two windows
//! behind the newest print: about 190 ms a pan step at 600 s. With nothing
//! new recorded, the frame stands and the held tape is the same fold placed
//! at the new end. These tests count the heap work of each pan step on the
//! thread doing it.
use super::*;
use quantick_engine::work_meter;

/// The held tape's window: the longest the trader runs.
const WINDOW_MS: i64 = 600_000;
/// Pan steps after the hold, each [`PAN_MS`] further back: every end stays
/// inside the blocks the hold folded.
const PANS: i64 = 10;
const PAN_MS: i64 = 5_000;
/// What one pan step may allocate: the request's keys and the held tape's
/// shell, whatever the window holds; a fold of the window allocates
/// megabytes. Calibrated at 1,872 bytes a step, declared at twice that,
/// rounded to a readable number.
const PAN_STEP_BYTES: u64 = 4 * 1_024;

#[test]
fn a_tape_pan_step_redraws_only_the_held_tape() {
    let mut session = session(11, false, WINDOW_MS);
    let bars = session.bars.len();
    let ask = request(&session, 0, bars, 2);
    let live = session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("the worker publishes");
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    let before = work_meter::tally();
    let hold = session.engine.project(&ask, SettledAge::Due);
    let hold_bytes = work_meter::tally().since(before).alloc_bytes;
    assert!(
        hold.is_some_and(|frame| !Arc::ptr_eq(&frame, &live)),
        "holding the tape draws the live half without the live book's lines"
    );
    let held = session.engine.published().past_tape.expect("a held tape");
    assert!(
        hold_bytes > 16 * PAN_STEP_BYTES,
        "the hold folds the window: {hold_bytes} bytes"
    );

    let drawn = session.engine.published();
    for step in 2..=PANS + 1 {
        let end_ms = session.latest_ms - step * PAN_MS;
        session.engine.set_tape_end(Some(end_ms));
        let started = Instant::now();
        let before = work_meter::tally();
        let frame = session
            .engine
            .project(&ask, SettledAge::Due)
            .expect("a frame");
        let bytes = work_meter::tally().since(before).alloc_bytes;
        let elapsed_ms = millis(started.elapsed());
        let past = session.engine.published().past_tape.expect("still held");
        println!("tape pan step {step}: {bytes} bytes, {elapsed_ms:.2} ms");
        assert!(
            bytes <= PAN_STEP_BYTES,
            "pan step {step} allocated {bytes} bytes, over {PAN_STEP_BYTES}: the window was \
             folded again"
        );
        assert_eq!(past.end_ms, end_ms, "pan step {step} moves the held end");
        assert!(
            Arc::ptr_eq(&past.projection, &held.projection),
            "pan step {step} keeps the fold the hold made"
        );
        assert!(
            drawn
                .frame
                .as_ref()
                .is_some_and(|drawn| Arc::ptr_eq(drawn, &frame)),
            "pan step {step} keeps the frame: the live half reads no held end"
        );
    }

    // The tape the drag ends on is the one a fresh engine folds there.
    let past = session.engine.published().past_tape.expect("still held");
    let mut fresh = self::session(11, false, WINDOW_MS);
    fresh
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    fresh.engine.set_tape_end(Some(past.end_ms));
    fresh
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    assert_eq!(
        fresh.engine.published().past_tape.as_deref(),
        Some(&*past),
        "a pan draws the tape a fresh fold at its end draws"
    );
}

/// A print recorded during the drag is read: the next pan step folds the
/// held tape again rather than keep a fold that lacks it.
#[test]
fn a_print_recorded_during_the_drag_folds_the_held_tape_again() {
    let mut session = session(11, false, WINDOW_MS);
    let bars = session.bars.len();
    let ask = request(&session, 0, bars, 2);
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let held = session.engine.published().past_tape.expect("a held tape");

    let end_ms = session.latest_ms - 2 * PAN_MS;
    session.delta();
    session.engine.set_tape_end(Some(end_ms));
    session
        .engine
        .project(&ask, SettledAge::Due)
        .expect("a frame");
    let past = session.engine.published().past_tape.expect("still held");
    assert!(
        !Arc::ptr_eq(&past.projection, &held.projection),
        "new history near the live edge is folded into the held tape"
    );
}
