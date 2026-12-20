//! A first hold of a ten-minute tape on the full-depth book folds a few
//! pieces of market time a pass, never the whole span: the live half is
//! drawn on every pass, the held tape is published only once whole, and the
//! whole tape is the one a fold of the span at once draws.
//!
//! The span is two blocks of the window, 1,200 s, about 190 ms to fold at
//! once in release; [`HELD_FOLD_PIECES_PER_PASS`] pieces of market time a
//! pass bound it.
use super::*;
use crate::projection::HELD_FOLD_PIECES_PER_PASS;

const WINDOW_MS: i64 = 600_000;
const BACK_MS: i64 = 5_000;

impl BookEngine {
    /// Project `request` again until the held tape is whole, as the worker
    /// comes back for it: for a test that reads the tape a hold publishes.
    pub(crate) fn project_held(
        &mut self,
        request: &ProjectionRequest,
        age: SettledAge,
    ) -> Option<Arc<VisibleOrderflow>> {
        let mut frame = self.project(request, age);
        while self.held_fold_pending() {
            frame = self.project(request, age);
        }
        frame
    }
}

/// Each row holds the tape and passes until it is whole, `delta` with a
/// delta at the live edge before each pass after the first: every pass
/// folds at most [`HELD_FOLD_PIECES_PER_PASS`] pieces and publishes no held
/// tape until it is whole, and the whole tape equals a fold of the span at
/// once over the same history.
#[test]
fn a_first_hold_folds_in_pieces_and_ends_on_the_whole_fold() {
    for delta in [false, true] {
        let mut session = session(11, false, WINDOW_MS);
        let end_ms = session.latest_ms - BACK_MS;
        let ask = |session: &Session| request(session, 0, session.bars.len(), 2);
        session.engine.project(&ask(&session), SettledAge::Due);
        session.engine.set_tape_end(Some(end_ms));
        let mut passes = 0;
        loop {
            if delta && passes > 0 {
                session.delta();
            }
            let frame = session.engine.project(&ask(&session), SettledAge::Due);
            passes += 1;
            assert!(
                frame.is_some(),
                "row delta={delta}: pass {passes} draws the live half"
            );
            let published = session.engine.published();
            let pieces = published.rebuilds.held_fold_pass_pieces;
            assert!(
                pieces <= HELD_FOLD_PIECES_PER_PASS as u64,
                "row delta={delta}: pass {passes} folded {pieces} pieces"
            );
            if !session.engine.held_fold_pending() {
                break;
            }
            assert!(
                published.past_tape.is_none(),
                "row delta={delta}: pass {passes} publishes no partial held tape"
            );
            assert!(published.rebuilds.held_fold_pending_pieces > 0);
        }
        assert!(
            passes > 1,
            "row delta={delta}: the hold folded the span in one pass"
        );
        let published = session.engine.published();
        assert_eq!(published.rebuilds.held_fold_pending_pieces, 0);
        let pieced = published.past_tape.expect("a whole held tape");

        let mut whole = self::session(11, false, WINDOW_MS);
        whole.engine.view.folds_whole = true;
        if delta {
            for _ in 1..passes {
                whole.delta();
            }
        }
        whole.engine.project(&ask(&whole), SettledAge::Due);
        whole.engine.set_tape_end(Some(end_ms));
        whole.engine.project(&ask(&whole), SettledAge::Due);
        assert!(!whole.engine.held_fold_pending());
        assert_eq!(
            whole.engine.published().past_tape.as_deref(),
            Some(&*pieced),
            "row delta={delta}: the tape folded in {passes} passes is the one folded at once"
        );
    }
}

/// What a hold's worker passes cost in release, folded at once (`whole`, as
/// before pieces) and in pieces: the first pass and its live half, the
/// dearest pass and how many until the tape is whole, after the worker's
/// steady live loop.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn first_hold_pass_cost() {
    for window_ms in [180_000, WINDOW_MS] {
        for whole in [true, false] {
            let mut session = session(15, false, window_ms);
            session.engine.view.folds_whole = whole;
            worker_loop(&mut session);
            let bars = session.bars.len();
            let ask = request(&session, 0, bars, u64::try_from(bars).unwrap());
            session.engine.project(&ask, SettledAge::Recent);
            session
                .engine
                .set_tape_end(Some(session.latest_ms - BACK_MS));
            let mut passes_ms = Vec::new();
            let mut first_live_ms = 0.0;
            loop {
                let started = Instant::now();
                let frame = session
                    .engine
                    .project_timed(&ask, SettledAge::Recent, Instant::now);
                std::hint::black_box(frame);
                passes_ms.push(millis(started.elapsed()));
                if passes_ms.len() == 1 {
                    first_live_ms = session.engine.last_live_ms;
                }
                if !session.engine.held_fold_pending() {
                    break;
                }
            }
            let worst = passes_ms.iter().copied().fold(0.0, f64::max);
            println!(
                "first_hold profile={} window_ms={window_ms} whole={whole} first_pass_ms={:.2} first_live_ms={first_live_ms:.2} worst_pass_ms={worst:.2} passes={} passes_ms={passes_ms:.1?}",
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                },
                passes_ms[0],
                passes_ms.len(),
            );
        }
    }
}
