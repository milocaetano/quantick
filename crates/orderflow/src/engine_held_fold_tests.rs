//! A first hold of a ten-minute tape on the full-depth book folds a few
//! pieces of market time a pass, never the whole span: the live half is
//! drawn on every pass, the held tape is published from the first pass on,
//! nearest its edge first, and the whole tape is the one a fold of the span
//! at once draws.
//!
//! The span is two blocks of the window, 1,200 s, about 190 ms to fold at
//! once in release; [`HELD_FOLD_PIECES_PER_PASS`] pieces of market time a
//! pass bound it.
use super::*;
use crate::projection::{FoldStep, HELD_FOLD_PIECES_PER_PASS, PastTape};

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
/// folds at most [`HELD_FOLD_PIECES_PER_PASS`] pieces and publishes a held
/// tape, and the whole tape equals a fold of the span at once over the
/// same history.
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
                published.past_tape.is_some(),
                "row delta={delta}: pass {passes} publishes the tape folded so far"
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

/// A shorter window, whose two blocks fold in a few passes in a debug build.
const SHORT_WINDOW_MS: i64 = 180_000;

/// How a held tape's passes went until it was whole.
struct Passes {
    count: usize,
    /// Pieces of marks folded in all.
    folded: u64,
    /// A whole tape stood published on every pass.
    shown: bool,
}

/// Project `ask` until the held tape is whole, as the worker comes back for
/// it, checking each pass against its bound: at most
/// [`HELD_FOLD_PIECES_PER_PASS`] pieces of marks, and the pieces left
/// shrinking by at most what the book reads a pass.
fn until_whole(
    session: &mut Session,
    ask: impl Fn(&Session) -> ProjectionRequest,
    row: &str,
) -> Passes {
    let book_pieces = FoldStep::book_pieces(HELD_FOLD_PIECES_PER_PASS) as u64;
    let mut passes = Passes {
        count: 0,
        folded: 0,
        shown: true,
    };
    let mut pending = None;
    loop {
        assert!(passes.count < 100, "row {row}: the fold never became whole");
        session.engine.project(&ask(session), SettledAge::Due);
        passes.count += 1;
        let published = session.engine.published();
        let rebuilds = &published.rebuilds;
        assert!(
            rebuilds.held_fold_pass_pieces <= HELD_FOLD_PIECES_PER_PASS as u64,
            "row {row}: pass {} folded {} pieces",
            passes.count,
            rebuilds.held_fold_pass_pieces
        );
        if let Some(before) = pending {
            let read = before - rebuilds.held_fold_pending_pieces.min(before);
            assert!(
                read <= book_pieces,
                "row {row}: pass {} read {read} pieces",
                passes.count
            );
        }
        pending = Some(rebuilds.held_fold_pending_pieces);
        passes.folded += rebuilds.held_fold_pass_pieces;
        passes.shown &= published.past_tape.is_some();
        if !session.engine.held_fold_pending() {
            return passes;
        }
    }
}

/// The held tape a fresh engine folds at once for `ask` at `end_ms`, over
/// the same history, after `prepare`.
fn folded_at_once(
    window_ms: i64,
    prepare: impl FnOnce(&mut Session),
    ask: impl Fn(&Session) -> ProjectionRequest,
    end_ms: i64,
) -> Arc<PastTape> {
    let mut whole = session(11, false, window_ms);
    whole.engine.view.folds_whole = true;
    prepare(&mut whole);
    whole.engine.project(&ask(&whole), SettledAge::Due);
    whole.engine.set_tape_end(Some(end_ms));
    whole.engine.project(&ask(&whole), SettledAge::Due);
    assert!(!whole.engine.held_fold_pending());
    whole.engine.published().past_tape.expect("a held tape")
}

/// The minute before where `tape`'s fold starts, at its edge, holds book
/// bands and marks, and its book reaches over it: nothing there reads as
/// book still loading.
fn draws_its_edge(tape: &PastTape, row: &str) {
    let until = tape.fold_anchor_ms();
    let from = until - 60_000;
    let heat = &tape.heat;
    assert!(
        heat.from_ms <= from && heat.until_ms >= until,
        "row {row}: the book read [{}, {}) misses [{from}, {until})",
        heat.from_ms,
        heat.until_ms
    );
    let at = |x: f64| heat.from_ms as f64 + x * (heat.until_ms - heat.from_ms) as f64;
    assert!(
        (heat.cells.iter()).any(|cell| at(cell.x1) > from as f64 && at(cell.x0) < until as f64),
        "row {row}: no book band in the last minute"
    );
    assert!(
        (tape.projection.aggressions.iter())
            .any(|mark| mark.last_timestamp_ms >= from && mark.first_timestamp_ms <= until),
        "row {row}: no mark in the last minute"
    );
    // Wherever the book is drawn, its prints are too: every five seconds
    // of it up to the edge holds a mark on this dense tape.
    for at in (heat.from_ms..heat.until_ms.min(tape.end_ms)).step_by(5_000) {
        assert!(
            (tape.projection.aggressions.iter())
                .any(|mark| mark.last_timestamp_ms >= at && mark.first_timestamp_ms < at + 5_000),
            "row {row}: book without prints at {at}"
        );
    }
}

/// Every mark and band of `partial` in the minute its fold started with is
/// the whole tape's over the same history: a tape drawn nearest its edge
/// first is a piece of the whole one, and the whole one recolours none of
/// its bands.
fn is_a_piece_of(partial: &PastTape, whole: &PastTape, row: &str) {
    let until = partial.fold_anchor_ms();
    let from = until - 60_000;
    let marks = |tape: &PastTape| {
        (tape.projection.aggressions.iter())
            .filter(|mark| (from..until).contains(&mark.first_timestamp_ms))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(marks(partial), marks(whole), "row {row}: the marks differ");
    let at = |heat: &crate::projection::PastHeat, x: f64| {
        heat.from_ms as f64 + x * (heat.until_ms - heat.from_ms) as f64
    };
    let (near, all) = (&partial.heat, &whole.heat);
    for cell in near
        .cells
        .iter()
        .filter(|cell| at(near, cell.x0) >= from as f64)
    {
        let mid = (at(near, cell.x0) + at(near, cell.x1)) / 2.0;
        assert!(
            all.cells.iter().any(|band| {
                (band.side, band.price_bucket, band.quantity)
                    == (cell.side, cell.price_bucket, cell.quantity)
                    && (band.intensity, band.alpha) == (cell.intensity, cell.alpha)
                    && at(all, band.x0) <= mid
                    && at(all, band.x1) >= mid
            }),
            "row {row}: the whole book draws {cell:?} otherwise"
        );
    }
}

/// A first hold from live, near now or five minutes back, then a pan one
/// and a half windows back: one pass draws book and marks in the last
/// minute before the edge, a piece of the whole tape its passes end on,
/// which is the one folded at once.
#[test]
fn one_pass_draws_the_minute_nearest_the_edge() {
    let ask = |session: &Session| request(session, 0, session.bars.len(), 2);
    // Each live session is held once from live; the pan goes on from it.
    let mut lives = [(); 2].map(|()| {
        let mut session = session(11, false, SHORT_WINDOW_MS);
        session.engine.project(&ask(&session), SettledAge::Due);
        session
    });
    let latest_ms = lives[0].latest_ms;
    for (row, live, end_ms) in [
        ("hold", 0, latest_ms - BACK_MS),
        ("hold five minutes back", 1, latest_ms - 300_000),
        ("pan", 0, latest_ms - BACK_MS - SHORT_WINDOW_MS * 3 / 2),
    ] {
        let session = &mut lives[live];
        session.engine.set_tape_end(Some(end_ms));
        session.engine.project(&ask(session), SettledAge::Due);
        assert!(
            session.engine.held_fold_pending(),
            "row {row}: one pass folded it whole"
        );
        let partial = session.engine.published().past_tape.expect("a held tape");
        assert_eq!(
            partial.end_ms, end_ms,
            "row {row}: the tape drawn is the old one"
        );
        draws_its_edge(&partial, row);
        let passes = until_whole(session, ask, row);
        assert!(passes.shown, "row {row}: a pass published no tape");
        let whole = session.engine.published().past_tape.expect("a whole tape");
        assert_eq!(
            whole,
            folded_at_once(SHORT_WINDOW_MS, |_| (), ask, end_ms),
            "row {row}: the tape folded nearest the edge first is the one folded at once"
        );
        is_a_piece_of(&partial, &whole, row);
    }
}

/// A held tape stays published through a request that returns before the
/// held tape is drawn (no price axis) and one that drops its fold (no
/// lane), and the hold goes on to the tape folded at once.
#[test]
fn a_request_that_draws_no_held_tape_keeps_the_one_published() {
    let blank = |session: &Session| {
        let mut ask = request(session, 0, session.bars.len(), 2);
        ask.price_range = (f64::NAN, f64::NAN);
        ask
    };
    let laneless = |session: &Session| {
        let mut ask = request(session, 0, session.bars.len(), 2);
        ask.lane = false;
        ask
    };
    type Ask = fn(&Session) -> ProjectionRequest;
    let rows: [(&str, Ask); 2] = [("no axis", blank), ("no lane", laneless)];
    let ask = |session: &Session| request(session, 0, session.bars.len(), 2);
    for (row, odd) in rows {
        let mut session = session(11, false, SHORT_WINDOW_MS);
        let end_ms = session.latest_ms - BACK_MS;
        session.engine.project(&ask(&session), SettledAge::Due);
        assert_eq!(
            session.engine.rebuilds.held_dropped, 0,
            "row {row}: a live pass drops no hold"
        );
        session.engine.set_tape_end(Some(end_ms));
        session.engine.project(&ask(&session), SettledAge::Due);
        let before = session.engine.published().past_tape;
        assert!(
            before.is_some(),
            "row {row}: the first pass publishes a tape"
        );
        let drops = session.engine.rebuilds.held_dropped;
        // Asked twice, as a repaint does: the fold is dropped once.
        session.engine.project(&odd(&session), SettledAge::Due);
        session.engine.project(&odd(&session), SettledAge::Due);
        assert!(
            !session.engine.held_fold_pending(),
            "row {row}: the worker would come back for a fold the request cannot draw"
        );
        let published = session.engine.published();
        assert_eq!(
            published.past_tape, before,
            "row {row}: the tape published changed"
        );
        assert!(
            published.rebuilds.held_dropped == drops + 1,
            "row {row}: drops counted"
        );
        assert_eq!(
            published.rebuilds.held_shown_end_ms,
            Some(end_ms),
            "row {row}"
        );
        let passes = until_whole(&mut session, ask, row);
        assert!(passes.shown, "row {row}: a pass published no tape");
        assert_eq!(
            session.engine.published().past_tape,
            Some(folded_at_once(SHORT_WINDOW_MS, |_| (), ask, end_ms)),
            "row {row}: the hold ends on the tape folded at once"
        );
    }
}

/// A pan that leaves the held blocks, back one block and then forward
/// again, copies the block the whole tape shares and folds only the one it
/// never held, while that whole tape stays drawn; the tape it ends on is
/// the one a fold at once draws there.
#[test]
fn a_pan_across_a_block_boundary_folds_only_the_new_block() {
    let mut session = session(11, false, SHORT_WINDOW_MS);
    let ask = |session: &Session| request(session, 0, session.bars.len(), 2);
    let held_ms = session.latest_ms - BACK_MS;
    let (block_ms, from_ms, _) = crate::projection::past_span(held_ms, SHORT_WINDOW_MS, 100);
    let block_pieces = (block_ms / FoldStep::piece_ms((100, 1))) as u64;
    session.engine.project(&ask(&session), SettledAge::Due);
    session.engine.set_tape_end(Some(held_ms));
    let first = until_whole(&mut session, ask, "first hold");
    assert!(
        first.folded > block_pieces,
        "a first hold folds both blocks, up to the newest print: {} pieces",
        first.folded
    );

    for (row, end_ms) in [
        ("back", from_ms + SHORT_WINDOW_MS - 1_000),
        ("forward", held_ms),
    ] {
        session.engine.set_tape_end(Some(end_ms));
        let pan = until_whole(&mut session, ask, row);
        assert!(
            pan.shown,
            "row {row}: the whole tape stays drawn while the pan folds"
        );
        assert!(
            (1..=block_pieces).contains(&pan.folded),
            "row {row}: the pan folded {} pieces in {} passes, more than the new block",
            pan.folded,
            pan.count
        );
        assert_eq!(
            session.engine.published().past_tape,
            Some(folded_at_once(SHORT_WINDOW_MS, |_| (), ask, end_ms)),
            "row {row}: the tape the pan folded is the one folded at once"
        );
    }
}

/// A lead the divider moved and a tape window a wheel notch moved, each
/// while the tape is held whole: the held tape is folded and read again in
/// bounded passes, never in one, while the whole tape before stays drawn,
/// and ends on the tape a fold at once draws. A price-axis move or zoom
/// alone is read in one pass: a book read on other rows may not stand in.
#[test]
fn a_held_change_folds_again_in_pieces() {
    let shifted = |session: &Session| {
        let mut ask = request(session, 0, session.bars.len(), 2);
        ask.price_range = (ask.price_range.0 + 20.0, ask.price_range.1 + 20.0);
        ask
    };
    let led = |session: &Session| {
        let mut ask = request(session, 0, session.bars.len(), 2);
        if let Some(zoom) = ask.dot_zoom.as_mut() {
            zoom.tape_lead_share = 0.1;
        }
        ask
    };
    let zoomed = |session: &Session| {
        let mut ask = request(session, 0, session.bars.len(), 2);
        ask.price_range = (ask.price_range.0 - 600.0, ask.price_range.1 + 600.0);
        ask
    };
    let plain = |session: &Session| request(session, 0, session.bars.len(), 2);
    let notch = |session: &mut Session| {
        session
            .engine
            .apply_visual_config(config(false, SHORT_WINDOW_MS + 60_000));
    };
    type Ask = fn(&Session) -> ProjectionRequest;
    type Change = Option<fn(&mut Session)>;
    let rows: [(&str, Ask, Change); 4] = [
        ("axis", shifted, None),
        ("zoom", zoomed, None),
        ("lead", led, None),
        ("window", plain, Some(notch)),
    ];
    for (row, ask, change) in rows {
        let mut session = session(11, false, SHORT_WINDOW_MS);
        let end_ms = session.latest_ms - BACK_MS;
        session.engine.project(&plain(&session), SettledAge::Due);
        session.engine.set_tape_end(Some(end_ms));
        until_whole(&mut session, plain, row);
        if let Some(change) = change {
            change(&mut session);
        }
        let again = until_whole(&mut session, ask, row);
        assert_eq!(
            again.count > 1,
            !matches!(row, "axis" | "zoom"),
            "row {row}: folded again in {} passes",
            again.count
        );
        assert!(again.shown, "row {row}: the whole tape stays drawn");
        // An axis move or zoom keeps the rows its book was read on and the
        // marks it placed: the painter moves both onto the axis
        // (`a_vertical_drag_over_a_held_tape_reads_no_book`), so a fold at
        // once on that axis alone is no oracle for it.
        if matches!(row, "axis" | "zoom") {
            continue;
        }
        let at_once = folded_at_once(
            SHORT_WINDOW_MS,
            |whole| {
                if let Some(change) = change {
                    whole.engine.project(&plain(whole), SettledAge::Due);
                    change(whole);
                }
            },
            ask,
            end_ms,
        );
        assert_eq!(
            session.engine.published().past_tape,
            Some(at_once),
            "row {row}: the tape folded again is the one folded at once"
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
                    first_live_ms = session.engine.stats.live_ms;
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

/// What a held pan across a block boundary costs in release, back and then
/// forward again, after a first hold made whole, and then a price-axis
/// move: the passes until the held tape is whole, the dearest pass, and the
/// pieces each pass folded, with the held book's and the whole held tape's
/// share of the dearest pass and of all passes.
#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn held_pan_pass_cost() {
    for window_ms in [180_000, WINDOW_MS] {
        let mut session = session(40, false, window_ms);
        worker_loop(&mut session);
        let bars = session.bars.len();
        let ask = request(&session, 0, bars, u64::try_from(bars).unwrap());
        session.engine.project(&ask, SettledAge::Recent);
        let held_ms = session.latest_ms - BACK_MS;
        let (_, from_ms, _) = crate::projection::past_span(held_ms, window_ms, 100);
        let back_ms = from_ms + window_ms - 1_000;
        let mut axis = ask.clone();
        axis.price_range = (ask.price_range.0 + 20.0, ask.price_range.1 + 20.0);
        for (step, end_ms, ask) in [
            ("first_hold", held_ms, &ask),
            ("pan_back", back_ms, &ask),
            ("pan_forward", held_ms, &ask),
            ("axis_move", held_ms, &axis),
        ] {
            session.engine.set_tape_end(Some(end_ms));
            let (mut passes_ms, mut pieces) = (Vec::new(), Vec::new());
            let (mut worst, mut worst_split) = (0.0, (0, 0));
            let mut sums = (0_u64, 0_u64);
            loop {
                let started = Instant::now();
                let frame = session
                    .engine
                    .project_timed(ask, SettledAge::Recent, Instant::now);
                std::hint::black_box(frame);
                let pass_ms = millis(started.elapsed());
                passes_ms.push(pass_ms);
                let rebuilds = session.engine.published().rebuilds;
                pieces.push(rebuilds.held_fold_pass_pieces);
                sums.0 += rebuilds.held_book_read_us;
                sums.1 += rebuilds.held_tape_fold_us;
                if pass_ms > worst {
                    worst = pass_ms;
                    worst_split = (rebuilds.held_book_read_us, rebuilds.held_tape_fold_us);
                }
                if !session.engine.held_fold_pending() {
                    break;
                }
            }
            println!(
                "held_pan profile={} window_ms={window_ms} step={step} passes={} worst_pass_ms={worst:.2} worst_book_us={} worst_tape_us={} book_sum_us={} held_sum_us={} pieces={pieces:?} passes_ms={passes_ms:.1?}",
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                },
                passes_ms.len(),
                worst_split.0,
                worst_split.1,
                sums.0,
                sums.1,
            );
        }
    }
}
