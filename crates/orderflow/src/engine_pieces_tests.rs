//! A window's book read in pieces (`projection::heat_blocks::pieces`): every
//! pass draws, the live edge goes on, and the last pass leaves what one read
//! of the whole window does.
use super::open_bar_tests::Book;
use super::settled_blocks_tests::settled_against_cold;
use super::settled_tiles_tests::rounded;
use super::*;
use crate::LiquidityEvidence;
use crate::projection::LiquidityEventPrimitive;
use crate::rebuild_cause::{Invalidation, SettledCause};

/// Ten minutes of book in 40 s bars, read 300 runs a build.
fn book(seed: u64) -> Book {
    let mut book = Book::new(40_000, seed, config(false, 15_000));
    book.advance(600_000, 100);
    book.session.engine.piece_runs = 300;
    book
}

/// The last `bars` bars, under a tape or not.
fn newest(book: &Book, bars: usize, tape: bool) -> ProjectionRequest {
    let to = book.session.bars.len();
    let mut ask = book.ask((to.saturating_sub(bars), to), MID, 100);
    ask.lane = tape;
    ask
}

fn heat(frame: &VisibleOrderflow) -> usize {
    frame.projection.heat_cells().count()
}

/// Build what `ask` asks until nothing is left to read, `between` passes the
/// feed going on. Every pass draws heat. Answers how many it took.
fn read_out(
    book: &mut Book,
    ask: impl Fn(&Book) -> ProjectionRequest,
    between: impl Fn(&mut Book),
) -> usize {
    for pass in 1..2_000 {
        let wanted = ask(book);
        let frame = book.session.engine.project(&wanted, SettledAge::Due);
        assert!(heat(&frame.expect("a frame")) > 0, "pass {pass} is empty");
        if !book.session.engine.book_read_pending() {
            return pass;
        }
        between(book);
    }
    panic!("the read never ends");
}

fn equals_one_read(book: &mut Book, ask: &ProjectionRequest, name: &str) {
    let (read, whole) = settled_against_cold(&mut book.session, ask);
    assert_eq!(rounded(&read), rounded(&whole), "{name}: heat");
    assert_eq!(
        read.liquidity_events, whole.liquidity_events,
        "{name}: reductions"
    );
}

#[test]
fn a_first_look_draws_at_every_pass_and_ends_as_one_read() {
    for tape in [true, false] {
        let mut book = book(61);
        let ask = move |book: &Book| newest(book, 12, tape);
        let passes = read_out(&mut book, ask, |book| book.advance(50, 50));
        assert!(passes > 5, "tape {tape}: {passes} passes");
        let ask = ask(&book);
        equals_one_read(&mut book, &ask, "first look");
    }
}

/// A view panned back is read from its middle and ends the same.
#[test]
fn a_view_panned_back_ends_as_one_read() {
    let mut book = book(67);
    let mut ask = book.ask((1, 10), MID, 100);
    ask.lane = false;
    ask.on_newest_bar = false;
    assert!(read_out(&mut book, |_| ask.clone(), |_| ()) > 3);
    equals_one_read(&mut book, &ask, "panned back");
}

/// A wider view and other bars are drawn at every pass too.
#[test]
fn a_zoom_out_and_another_timeframe_draw_at_every_pass() {
    for tape in [true, false] {
        let mut book = book(71);
        read_out(&mut book, |book| newest(book, 3, tape), |_| ());
        let wide = move |book: &Book| newest(book, 14, tape);
        assert!(read_out(&mut book, wide, |book| book.advance(50, 50)) > 3);
        let ask = wide(&book);
        equals_one_read(&mut book, &ask, "zoom out");

        let bars = std::mem::take(&mut book.session.bars);
        book.session.bars = (bars.chunks(3))
            .map(|bars| {
                let mut bar = bars[0].clone();
                bars[1..].iter().for_each(|later| bar.absorb(later));
                bar
            })
            .collect();
        book.bar_ms *= 3;
        let recut = move |book: &Book| newest(book, 5, tape);
        read_out(&mut book, recut, |book| book.advance(50, 50));
        let ask = recut(&book);
        equals_one_read(&mut book, &ask, "timeframe");
    }
}

/// The newest print and the live edge are drawn while older bars are read.
#[test]
fn the_live_edge_goes_on_while_the_book_is_read() {
    let mut book = book(73);
    let (mut passes, mut last) = (0, None);
    loop {
        let ask = newest(&book, 12, true);
        let frame = (book.session.engine.project(&ask, SettledAge::Due)).expect("a frame");
        let edge = frame.projection.lane_ms.expect("a tape").1;
        assert!(
            last.is_none_or(|last| edge > last),
            "pass {passes}: the edge stood still"
        );
        last = Some(edge);
        if !book.session.engine.book_read_pending() {
            break;
        }
        passes += 1;
        book.advance(50, 50);
    }
    assert!(passes > 5);
}

/// A view that comes back mid-read is drawn at once: the other's read is
/// dropped, and what it read is kept.
#[test]
fn a_view_that_comes_back_drops_the_read_under_way() {
    let mut book = book(79);
    let near = newest(&book, 2, false);
    read_out(&mut book, |_| near.clone(), |_| ());
    let far = newest(&book, 14, false);
    let whole = read_out(&mut self::book(79), |_| far.clone(), |_| ());
    for _ in 0..3 {
        book.session.engine.project(&far, SettledAge::Due);
    }
    assert!(book.session.engine.book_read_pending());
    assert_eq!(read_out(&mut book, |_| near.clone(), |_| ()), 1);
    let rest = read_out(&mut book, |_| far.clone(), |_| ());
    assert!(rest < whole, "{rest} of {whole} passes");
}

/// A half dropped by a new setting stands in while its bars are read anew,
/// and never answers for them once that read is given up.
#[test]
fn a_dropped_half_answers_no_request() {
    let regrouped = |book: &mut Book| {
        let ask = newest(book, 12, false);
        read_out(book, |_| ask.clone(), |_| ());
        let mut visual = config(false, 15_000);
        visual.display_grouping = crate::DisplayGrouping::Multiple(5);
        book.session.engine.apply_visual_config(visual);
        book.session.engine.project(&ask, SettledAge::Due);
        assert!(book.session.engine.book_read_pending());
        ask
    };

    let mut book = self::book(89);
    let ask = regrouped(&mut book);
    let mut empty = ask.clone();
    empty.closed.clear();
    empty.partial = None;
    assert!((book.session.engine.project(&empty, SettledAge::Due)).is_none());
    read_out(&mut book, |_| ask.clone(), |_| ());
    equals_one_read(&mut book, &ask, "after an empty request");
    let mut causes = book.session.engine.rebuilds.recent_settled.iter();
    let named =
        |cause: &SettledCause| matches!(cause, SettledCause::Invalidated(Invalidation::Config(_)));
    assert!(causes.any(named), "the setting is named by what it rebuilt");

    let mut book = self::book(89);
    let ask = regrouped(&mut book);
    let mut tape = ask.clone();
    tape.price_range.1 += 200.0;
    let sides = SideRequests {
        trail: Some(ask.clone()),
        tape: Some(tape),
    };
    let engine = &mut book.session.engine;
    engine.open_sides(&sides);
    let mut trail = None;
    for _ in 0..500 {
        trail = engine.on_trail(|engine| engine.project(&ask, SettledAge::Due));
        if !engine.trail_reads() {
            break;
        }
    }
    let grouping = trail
        .flatten()
        .expect("a frame")
        .projection
        .effective_grouping;
    assert_eq!(grouping.multiple, 5, "the trail opened on its own");
}

/// A book dropped while nothing is shown is never drawn again.
#[test]
fn a_dropped_book_stands_in_for_nothing() {
    let mut book = book(97);
    let ask = newest(&book, 6, false);
    read_out(&mut book, |_| ask.clone(), |_| ());
    let dropped_ms = book.session.latest_ms;
    let mut hidden = config(false, 15_000);
    (hidden.show_depth, hidden.show_liquidity) = (false, false);
    (hidden.show_aggressions, hidden.volume_dots.enabled) = (false, false);
    hidden.live_lane.enabled = false;
    let engine = &mut book.session.engine;
    engine.apply_visual_config(hidden);
    assert!(engine.project(&ask, SettledAge::Due).is_none());
    engine.apply_grouping_now(Decimal::from(10));
    book.reconnect();
    book.advance(400_000, 100);
    (book.session.engine).apply_visual_config(config(false, 15_000));
    let ask = newest(&book, 8, false);
    let first = book.session.engine.project(&ask, SettledAge::Due);
    assert!(book.session.engine.book_read_pending());
    assert!(first.is_none_or(|frame| frame.opens.iter().all(|open| *open >= dropped_ms)));
}

/// The open bar's reductions are all there once it is read, those beside the
/// tape too: a live half matched while they were missing is matched again.
#[test]
fn the_open_bar_ends_with_every_reduction() {
    let mut book = Book::new(400_000, 83, config(false, 15_000));
    let trade = |book: &mut Book, span_ms: i64| {
        for _ in 0..span_ms / 50 {
            book.advance(50, 50);
            // At the best ask, which it can have taken from.
            book.print_at(MID + TICK, 0);
        }
    };
    trade(&mut book, 300_000);
    book.session.engine.piece_runs = 300;
    let ask = |book: &Book| newest(book, 1, true);
    assert!(read_out(&mut book, ask, |book| trade(book, 50)) > 3);
    trade(&mut book, 50);
    let ask = ask(&book);
    let reductions = |book: &mut Book| {
        let frame = book.session.engine.project(&ask, SettledAge::Due);
        frame.expect("a frame").projection.liquidity_events.clone()
    };
    let read = reductions(&mut book);
    book.session.engine.settled_cache = SettledCache::default();
    book.session.engine.last_frame = None;
    book.session.engine.piece_runs = usize::MAX;
    let whole = reductions(&mut book);
    let aligned =
        |event: &&LiquidityEventPrimitive| event.evidence == LiquidityEvidence::AggressionAligned;
    let matched = whole.iter().filter(aligned).count();
    assert!(matched > 20, "{matched} matched with a print");
    assert_eq!(read, whole);
}

/// A native tape that starts in the bar before a young one is handed that
/// bar's reductions from its own read: no build reads the bar again.
#[test]
fn a_tape_that_starts_in_a_bar_just_read_reads_it_once() {
    let mut visual = config(false, 15_000);
    visual.live_lane.enabled = true;
    visual.live_lane.native_tape = true;
    let mut book = Book::new(120_000, 83, visual);
    book.advance(602_000, 100);
    book.session.engine.piece_runs = 300;
    let mut costs = Vec::new();
    loop {
        let ask = newest(&book, 4, true);
        let before = book.session.engine.settled_cache.blocks.stats();
        let _ = book.session.engine.project(&ask, SettledAge::Due);
        let after = book.session.engine.settled_cache.blocks.stats();
        costs.push(after.since(before).runs_swept);
        if !book.session.engine.book_read_pending() {
            break;
        }
        book.advance(50, 50);
    }
    // The first draws the tape, before any bar is read.
    assert!(costs[1..].iter().all(|cost| *cost < 1_200), "{costs:?}");
    let ask = newest(&book, 4, true);
    let (read, whole) = settled_against_cold(&mut book.session, &ask);
    assert_eq!(read.live_events, whole.live_events, "reductions handed");
    assert_eq!(read.live_unmatched, whole.live_unmatched);
}
