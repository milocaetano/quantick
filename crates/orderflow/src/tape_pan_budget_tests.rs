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
use crate::rebuild_cause::TapeRefold;
use quantick_engine::work_meter;
use std::collections::BTreeMap;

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
/// What one pan step after a delta may allocate without the tape's book: the
/// live half and copying the held cells and marks; folding the window
/// allocates about 180 MB. Calibrated at 28.5 MB a step, declared at about
/// one and a half times that.
const NEW_DATA_STEP_BYTES: u64 = 44 * 1_024 * 1_024;
/// What one pan step after a delta may allocate with the tape's book drawn,
/// when the settled half stands: the live half and held marks over the book,
/// and the held book going on from its last read. Reading the whole held book
/// again makes it about 83 MB, and refolding both tapes past retention about
/// 220 MB. Calibrated at 48.1 MB a step within retention and 49.9 MB past
/// it (decimal megabytes; the budget is 62 MiB, 65.0 MB). The first
/// continued live pass after a fold also seals the folded cells into one
/// shared chunk, about 5.4 MB the meter counts as an allocation where
/// growing a list in place was a reallocation it does not count: 61.8 MB
/// within retention and 63.5 MB past it. The held book is read on the price
/// rows, three screens tall, not the axis alone: 64.6 MB within retention
/// and 66.5 MB past it, under the budget (65 MiB, 68.2 MB) by about 2.5%.
const NEW_DATA_BOOK_STEP_BYTES: u64 = 65 * 1_024 * 1_024;

#[test]
fn a_tape_pan_step_redraws_only_the_held_tape() {
    let mut session = session(11, false, WINDOW_MS);
    let bars = session.bars.len();
    let ask = request(&session, 0, bars, 2);
    let live = session
        .engine
        .project_held(&ask, SettledAge::Due)
        .expect("the worker publishes");
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    let before = work_meter::tally();
    let hold = session.engine.project_held(&ask, SettledAge::Due);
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
            .project_held(&ask, SettledAge::Due)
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
        .project_held(&ask, SettledAge::Due)
        .expect("a frame");
    fresh.engine.set_tape_end(Some(past.end_ms));
    fresh
        .engine
        .project_held(&ask, SettledAge::Due)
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
        .project_held(&ask, SettledAge::Due)
        .expect("a frame");
    let held = session.engine.published().past_tape.expect("a held tape");

    let end_ms = session.latest_ms - 2 * PAN_MS;
    session.delta();
    session.engine.set_tape_end(Some(end_ms));
    session
        .engine
        .project_held(&ask, SettledAge::Due)
        .expect("a frame");
    let past = session.engine.published().past_tape.expect("still held");
    assert!(
        !Arc::ptr_eq(&past.projection, &held.projection),
        "new history near the live edge is folded into the held tape"
    );
}

/// A pan step after new prints at the live edge folds only the windows they
/// reached: the held tape continues its last fold, at a fraction of what
/// folding the window costs, and draws what a fresh fold draws.
#[test]
fn a_pan_step_after_new_prints_continues_the_held_fold() {
    let mut config = config(false, WINDOW_MS);
    // Without the tape's book, a step costs the live half and the held marks.
    config.live_lane.show_depth = false;
    let mut session = session_with(11, config.clone());
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    let hold = |session: &mut Session| {
        let ask = request(session, 0, session.bars.len(), 2);
        let before = work_meter::tally();
        session
            .engine
            .project_held(&ask, SettledAge::Recent)
            .expect("a frame");
        work_meter::tally().since(before).alloc_bytes
    };
    let hold_bytes = hold(&mut session);
    let only_the_hold_refolded = BTreeMap::from([(TapeRefold::Unsealed, 1)]);
    assert_eq!(
        session.engine.published().rebuilds.held_tape_refolded,
        only_the_hold_refolded,
        "the hold folds the window once"
    );
    assert!(
        hold_bytes > 3 * NEW_DATA_STEP_BYTES,
        "the hold folds the window: {hold_bytes} bytes"
    );

    for step in 2..=PANS + 1 {
        session.delta();
        session
            .engine
            .set_tape_end(Some(session.latest_ms - step * PAN_MS));
        let bytes = hold(&mut session);
        println!("new-data tape pan step {step}: {bytes} bytes");
        let rebuilds = session.engine.published().rebuilds;
        assert_eq!(
            rebuilds.held_tape_refolded, only_the_hold_refolded,
            "pan step {step} continues the held fold"
        );
        assert!(
            bytes <= NEW_DATA_STEP_BYTES,
            "pan step {step} allocated {bytes} bytes, over {NEW_DATA_STEP_BYTES}: the window \
             was folded again"
        );
    }
    assert!(
        session.engine.published().rebuilds.held_tape_continued > 0,
        "new prints near the live edge were folded into the held tape"
    );

    // The tape the drag ends on is the one a fresh engine folds there.
    let past = session.engine.published().past_tape.expect("still held");
    let mut fresh = session_with(11, config);
    for _ in 2..=PANS + 1 {
        fresh.delta();
    }
    fresh.engine.set_tape_end(Some(past.end_ms));
    hold(&mut fresh);
    assert_eq!(
        fresh.engine.published().past_tape.as_deref(),
        Some(&*past),
        "a continued held tape is the tape a fresh fold at its end draws"
    );
}

/// With the tape's book drawn, prints are keyed on its coverage: a pan step
/// after a delta still continues the held fold, and draws what a fresh fold
/// draws.
#[test]
fn a_pan_step_after_new_prints_over_the_book_continues_the_held_fold() {
    let mut session = session(11, false, WINDOW_MS);
    let project = |session: &mut Session| {
        let ask = request(session, 0, session.bars.len(), 2);
        session
            .engine
            .project_held(&ask, SettledAge::Recent)
            .expect("a frame");
    };
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    project(&mut session);
    // The hold folds in pieces, each going on from the last.
    let hold_folds = session.engine.published().rebuilds.held_tape_continued;
    session.delta();
    session
        .engine
        .set_tape_end(Some(session.latest_ms - 2 * PAN_MS));
    project(&mut session);
    let published = session.engine.published();
    assert_eq!(published.rebuilds.held_tape_continued, hold_folds + 1);
    let past = published.past_tape.expect("still held");

    let mut fresh = self::session(11, false, WINDOW_MS);
    fresh.delta();
    fresh.engine.set_tape_end(Some(past.end_ms));
    project(&mut fresh);
    assert_eq!(
        fresh.engine.published().past_tape.as_deref(),
        Some(&*past),
        "a continued held tape over the book is the tape a fresh fold draws"
    );
}

/// With the tape's book drawn, a pan step after a delta builds only chunks
/// the book sealed since: the held book is placed from the ones already read
/// (`projection/tape/held/past_book.rs`). So it
/// does in a session past retention, every delta truncating the history
/// behind the held window, a bid in the window resting since before the
/// cutoff: the tapes' folds go on across the cut too, as it lies before what
/// they show (#2029).
#[test]
fn a_pan_step_after_new_book_goes_on_reading_the_held_book() {
    let mut past_retention = config(false, WINDOW_MS);
    // Twenty-two minutes recorded: the held book begins at the ten-minute
    // block edge, and thirteen minutes of retention cut before it.
    past_retention.retention_ms = 13 * 60_000;
    for (case, mut session, truncated) in [
        ("within retention", session(11, false, WINDOW_MS), false),
        (
            "past retention",
            session_churning(22, past_retention, 0, Some(MID - 20 * TICK)),
            true,
        ),
    ] {
        goes_on_reading_the_held_book(case, &mut session, truncated);
    }
}

fn goes_on_reading_the_held_book(case: &str, session: &mut Session, truncated: bool) {
    assert_eq!(
        (session.engine.history.truncated_through_ms())
            .is_some_and(|cutoff_ms| cutoff_ms > START_MS),
        truncated,
        "{case}: whether retention truncated the recorded history"
    );
    let step = |session: &mut Session| {
        let ask = request(session, 0, session.bars.len(), 2);
        let before = work_meter::tally();
        session
            .engine
            .project_held(&ask, SettledAge::Recent)
            .expect("a frame");
        work_meter::tally().since(before).alloc_bytes
    };
    session
        .engine
        .set_tape_end(Some(session.latest_ms - PAN_MS));
    let hold_bytes = step(session);
    let only_the_hold_read = BTreeMap::from([(TapeRefold::Unsealed, 1)]);
    let hold_tiles = session.engine.published().rebuilds.tape_tiles_built;
    let hold_book_ms = session.engine.history.latest_book_ms().unwrap();
    let mut settled = session.engine.published().rebuilds.settled.clone();
    let mut budgeted = 0;
    for pan in 2..=PANS + 1 {
        session.delta();
        session
            .engine
            .set_tape_end(Some(session.latest_ms - pan * PAN_MS));
        let bytes = step(session);
        let rebuilds = session.engine.published().rebuilds;
        println!("{case}: new-book tape pan step {pan}: {bytes} bytes (hold {hold_bytes})");
        let book_ms = session.engine.history.latest_book_ms().unwrap();
        let passed = book_ms.div_euclid(30_000) - hold_book_ms.div_euclid(30_000);
        assert!(
            rebuilds.tape_tiles_built - hold_tiles <= passed as u64,
            "{case}: pan step {pan} built {} tiles, {passed} chunks passed",
            rebuilds.tape_tiles_built - hold_tiles
        );
        // A bar closing rebuilds the settled half, whatever the tape does.
        let stood = rebuilds.settled == settled;
        settled.clone_from(&rebuilds.settled);
        budgeted += usize::from(stood);
        assert!(
            !stood || bytes <= NEW_DATA_BOOK_STEP_BYTES,
            "{case}: pan step {pan} allocated {bytes} bytes, over {NEW_DATA_BOOK_STEP_BYTES}: \
             the book or a tape was folded again"
        );
        assert_eq!(
            (
                rebuilds.held_tape_refolded.clone(),
                rebuilds.tape_refolded.get(&TapeRefold::Coverage)
            ),
            (only_the_hold_read.clone(), None),
            "{case}: pan step {pan} goes on from the tapes' last folds"
        );
    }
    assert!(
        budgeted > 0,
        "{case}: some pan step left the settled half standing"
    );
    assert!(
        hold_bytes > 3 * NEW_DATA_BOOK_STEP_BYTES,
        "{case}: the hold reads the whole book: {hold_bytes} bytes"
    );

    // The tape the drag ends on is the one folded and read from scratch at
    // its end, over the same history: releasing the hold drops every fold.
    let continued = session.engine.published().past_tape.expect("still held");
    let refolds = |session: &Session| {
        let rebuilds = session.engine.published().rebuilds;
        rebuilds
            .held_tape_refolded
            .get(&TapeRefold::Unsealed)
            .copied()
    };
    let before = refolds(session).unwrap_or(0);
    session.engine.set_tape_end(None);
    step(session);
    session.engine.set_tape_end(Some(continued.end_ms));
    step(session);
    assert_eq!(
        refolds(session),
        Some(before + 1),
        "{case}: the tape was folded from scratch"
    );
    assert_eq!(
        session.engine.published().past_tape.as_deref(),
        Some(&*continued),
        "{case}: a continued held tape and book are what a fresh fold draws"
    );
}

/// A held tape dragged back and forth over time already read builds no tile
/// while the live lane reads beside it: on the widest window, and once the
/// price zooms left behind fill the store.
#[test]
fn a_drag_over_read_time_beside_the_live_lane_builds_no_tile() {
    for (case, minutes, window_min, zooms) in [
        ("the widest window", 75, 30, &[150][..]),
        ("after two zooms", 50, 15, &[330, 700, 150][..]),
    ] {
        let mut session = session(minutes, false, window_min * 60_000);
        let bars = session.bars.len();
        let mut step = |end_back_ms: i64, half_height: i64| {
            session.delta();
            let mut ask = request(&session, bars - 1, bars, 2);
            ask.price_range = ((MID - half_height) as f64, (MID + half_height) as f64);
            let engine = &mut session.engine;
            let before = engine.published().rebuilds.tape_tiles_built;
            engine.set_tape_end(Some(session.latest_ms - end_back_ms));
            engine.project_held(&ask, SettledAge::Recent);
            engine.published().rebuilds.tape_tiles_built - before
        };
        let ends = [2 * 60_000, (window_min + 5) * 60_000];
        for &zoom in zooms {
            for end in ends {
                step(end, zoom);
            }
        }
        let zoom = zooms[zooms.len() - 1];
        let built: Vec<u64> = (0..6).map(|at| step(ends[at % 2], zoom)).collect();
        // The book may pass one chunk's end meanwhile.
        assert!(
            built.iter().sum::<u64>() <= 1,
            "{case}: tiles built a step {built:?}"
        );
    }
}
