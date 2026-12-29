//! With the tape closed each bar keeps its dots and the reductions they were
//! matched with (`projection::heat_blocks::bar_dots`): added to in any
//! pieces, they equal one match of the whole tape.
use super::open_bar_tests::Book;
use super::*;
use crate::projection::matched_at_once;
use crate::{AggressionPrimitive, LiquidityEventPrimitive};

fn closed_lane() -> HeatmapConfig {
    let mut visual = config(false, 15_000);
    visual.show_depth = true;
    visual.live_lane.enabled = false;
    visual.live_lane.native_tape = false;
    visual.liquidity_correlation_ms = 250;
    // Few rows, so chains of matches run long.
    visual.display_grouping = crate::DisplayGrouping::Multiple(10);
    visual
}

type Marks = (Vec<AggressionPrimitive>, Vec<LiquidityEventPrimitive>);

fn in_order((mut dots, mut events): Marks) -> Marks {
    dots.sort_by_key(|dot| (dot.first_timestamp_ms, dot.price_bucket, dot.agg_id));
    // What happens on the slice's last instant shows with the next.
    events.retain(|event| event.x < 1.0);
    events.sort_by_key(|event| (event.timestamp_ms, event.event_id));
    (dots, events)
}

/// What the engine draws of bars `ask` names, all its book read.
fn drawn(book: &mut Book, ask: &ProjectionRequest) -> Marks {
    let engine = &mut book.session.engine;
    let mut frame = engine.project(ask, SettledAge::Due).expect("a frame");
    while engine.book_read_pending() {
        frame = engine.project(ask, SettledAge::Due).expect("a frame");
    }
    let marks = &frame.projection;
    in_order((
        marks.aggressions.to_vec(),
        marks.liquidity_events.iter().cloned().collect(),
    ))
}

fn at_once(book: &Book, ask: &ProjectionRequest) -> Marks {
    let engine = &book.session.engine;
    let timeline = engine.timeline(ask, None);
    let half = engine.settled_cache.half.as_ref().expect("a settled half");
    let rows = engine.settled_cache.rows.expect("price rows");
    let dots = engine.dots(ask).expect("dots");
    let marks = matched_at_once(
        &engine.history,
        &timeline,
        rows.window().expect("price rows"),
        half.settled.effective_grouping,
        &dots,
    );
    in_order((marks.aggressions, marks.liquidity_events))
}

/// Equal, or the first mark that differs.
fn assert_same<T: PartialEq + std::fmt::Debug>(drawn: &[T], all: &[T], name: &str) {
    let differs = drawn.iter().zip(all).position(|(a, b)| a != b);
    let at = differs.unwrap_or(drawn.len().min(all.len()));
    assert!(
        drawn == all,
        "{name}: {} against {}, at {at} {:#?} against {:#?}",
        drawn.len(),
        all.len(),
        drawn.get(at),
        all.get(at)
    );
}

fn ask(book: &Book, (from, to): (usize, usize), centre: i64) -> ProjectionRequest {
    let mut ask = book.ask((from, to), centre, 100);
    ask.lane = false;
    ask.dot_zoom.as_mut().expect("dots").native_tape = false;
    ask
}

/// `span_ms` more of the book, with buys all over the offers.
fn feed(book: &mut Book, steps: &mut Lcg, (span_ms, every_ms): (i64, i64)) {
    for _ in 0..span_ms / every_ms {
        book.advance(every_ms, every_ms);
        for _ in 0..steps.below(3) {
            book.print_at(MID + (1 + steps.below(60)) * TICK, 0);
        }
    }
}

#[test]
fn bars_matched_in_pieces_equal_one_match_of_the_tape() {
    let mut aligned = 0;
    for seed in 1..=12 {
        let mut book = Book::new(20_000, seed, closed_lane());
        if seed % 3 == 0 {
            book.session.engine.piece_runs = 40;
        }
        let mut steps = Lcg(seed + 300);
        feed(&mut book, &mut steps, (50_000, 90));
        let (mut back, mut centre, mut level) = (0, MID, 1);
        for step in 0..60 {
            let name = match steps.below(10) {
                0..=2 => {
                    let span_ms = 100 + steps.below(3_000);
                    feed(&mut book, &mut steps, (span_ms, 30));
                    "new book"
                }
                3 => {
                    let late_ms = steps.below(40_000);
                    book.print_at(MID, -late_ms);
                    "a late print"
                }
                4 => {
                    book.reconnect();
                    "a gap"
                }
                5 => {
                    back = steps.below(3) as usize;
                    "a drag"
                }
                6 => {
                    centre = MID + (steps.below(41) - 20) * TICK;
                    "a price move"
                }
                7 => {
                    level = [1, 2, 5][steps.below(3) as usize];
                    "another level"
                }
                8 => {
                    for _ in 0..200 {
                        book.advance(30, 30);
                        book.print_at(MID + steps.below(60) * TICK, -steps.below(80));
                    }
                    "prints out of order"
                }
                _ => {
                    feed(&mut book, &mut steps, (20_000, 100));
                    "a bar closing"
                }
            };
            let to = book.session.bars.len() - back;
            let mut ask = ask(&book, (to.saturating_sub(4), to), centre);
            ask.dot_zoom.as_mut().expect("dots").candle_level_ticks = level;
            let (dots, events) = drawn(&mut book, &ask);
            let (all_dots, all_events) = at_once(&book, &ask);
            let name = format!("seed {seed}, step {step}: {name}");
            assert_same(&events, &all_events, &name);
            assert_same(&dots, &all_dots, &name);
            aligned += (dots.iter())
                .filter(|dot| dot.matched_quantity > Decimal::ZERO)
                .count();
        }
    }
    assert!(aligned > 1_000, "{aligned} dots matched a reduction");
}

/// A buy on one side of a bar's open and the reduction it took on the other
/// match, once the reduction is in, and stay so for good.
#[test]
fn a_match_across_a_bars_open_settles_and_stays() {
    let mut visual = closed_lane();
    visual.display_grouping = crate::DisplayGrouping::Native;
    let mut book = Book::new(10_000, 5, visual);
    let offer = MID + TICK * 200;
    feed(&mut book, &mut Lcg(1), (9_000, 100));
    book.update(0, Vec::new(), vec![level(offer, 50)]);
    let open_ms = book.session.bars[0].open_time;
    let to_close = open_ms + 9_900 - book.session.latest_ms;
    book.advance(to_close, to_close);
    book.print_at(offer, 0);
    let bought = |book: &mut Book| {
        let mut ask = ask(book, (0, book.session.bars.len()), offer);
        ask.price_range = ((offer - 100) as f64, (offer + 100) as f64);
        let (dots, _) = drawn(book, &ask);
        let dot = dots.iter().find(|dot| dot.price == Decimal::from(offer));
        dot.expect("the buy").matched_quantity
    };
    assert_eq!(bought(&mut book), Decimal::ZERO);
    book.advance(150, 150);
    assert_eq!(book.session.bars.len(), 2, "the next bar opened");
    assert_eq!(bought(&mut book), Decimal::ZERO);
    book.update(0, Vec::new(), vec![level(offer, 0)]);
    let matched = bought(&mut book);
    assert!(matched > Decimal::ZERO);
    for _ in 0..30 {
        feed(&mut book, &mut Lcg(2), (1_000, 100));
        assert_eq!(bought(&mut book), matched);
    }
}

/// Another dot level is matched in pieces: a frame draws the old dots or the
/// new, never none and never both.
#[test]
fn another_level_waits_behind_the_dots_on_screen() {
    let mut book = Book::new(40_000, 61, closed_lane());
    feed(&mut book, &mut Lcg(3), (300_000, 50));
    book.session.engine.piece_runs = 40;
    let mut wanted = ask(&book, (0, book.session.bars.len()), MID);
    drawn(&mut book, &wanted);
    wanted.dot_zoom.as_mut().expect("dots").candle_level_ticks = 5;
    let mut passes = 0;
    loop {
        let frame = book.session.engine.project(&wanted, SettledAge::Due);
        let frame = frame.expect("a frame");
        let mut spans = frame
            .projection
            .aggressions
            .iter()
            .map(|dot| dot.price_span);
        let first = spans.next().expect("dots at every pass");
        assert!(spans.all(|span| span == first), "pass {passes}");
        passes += 1;
        if !book.session.engine.book_read_pending() {
            break;
        }
    }
    assert!(passes > 3, "{passes} passes");
    assert_eq!(drawn(&mut book, &wanted), at_once(&book, &wanted));
}

/// A bar whose book is still being read already shows every print, on its
/// own price: no dot is larger than when all is read.
#[test]
fn a_bar_half_read_shows_its_prints_where_they_traded() {
    let mut book = Book::new(20_000, 63, closed_lane());
    feed(&mut book, &mut Lcg(6), (70_000, 50));
    book.session.engine.piece_runs = 20;
    let wanted = ask(&book, (1, 2), MID);
    let mut half_read = Vec::new();
    loop {
        let frame = book.session.engine.project(&wanted, SettledAge::Due);
        let dots = &frame.expect("a frame").projection.aggressions;
        half_read.push(in_order((dots.to_vec(), Vec::new())).0);
        if !book.session.engine.book_read_pending() {
            break;
        }
    }
    let sizes = |dots: &[AggressionPrimitive]| -> Vec<_> {
        (dots.iter())
            .map(|dot| (dot.price, dot.first_timestamp_ms, dot.quantity))
            .collect()
    };
    let whole = sizes(&half_read.pop().expect("a pass"));
    assert!(half_read.len() > 5 && whole.len() > 20);
    for dots in &half_read {
        assert_eq!(sizes(dots), whole);
    }
}

/// The depth map hidden takes the reductions with it, and brings them back.
#[test]
fn a_hidden_depth_map_hands_on_no_reduction() {
    let mut book = Book::new(20_000, 64, closed_lane());
    feed(&mut book, &mut Lcg(8), (50_000, 50));
    let wanted = ask(&book, (0, book.session.bars.len()), MID);
    let before = drawn(&mut book, &wanted);
    assert!(!before.1.is_empty());
    for shown in [false, true] {
        let mut visual = book.session.engine.config.clone();
        visual.show_depth = shown;
        book.session.engine.apply_visual_config(visual);
        let marks = drawn(&mut book, &wanted);
        assert_eq!(marks.1.is_empty(), !shown);
        assert!(!shown || marks == before);
    }
}

/// Longer bars or another contrast draw dots at every pass, and end as one
/// match of the tape.
#[test]
fn another_bar_length_or_contrast_never_empties_the_chart() {
    let mut book = Book::new(20_000, 62, closed_lane());
    feed(&mut book, &mut Lcg(4), (300_000, 50));
    book.session.engine.piece_runs = 40;
    let mut wanted = ask(&book, (0, book.session.bars.len()), MID);
    drawn(&mut book, &wanted);
    for change in ["bar length", "contrast"] {
        if change == "bar length" {
            wanted.closed = (wanted.closed.chunks(2))
                .map(|pair| Bar {
                    open_time: pair[0].open_time,
                    ..pair[pair.len() - 1].clone()
                })
                .collect();
        } else {
            let mut visual = book.session.engine.config.clone();
            visual.gamma *= 0.5;
            book.session.engine.apply_visual_config(visual);
        }
        for pass in 0.. {
            let frame = book.session.engine.project(&wanted, SettledAge::Due);
            let dots = frame.expect("a frame").projection.aggressions.len();
            assert!(dots > 0, "{change}, pass {pass}");
            if !book.session.engine.book_read_pending() {
                break;
            }
        }
        assert_eq!(
            drawn(&mut book, &wanted),
            at_once(&book, &wanted),
            "{change}"
        );
    }
}

/// Book evicted from a bar already matched changes none of the marks left.
#[test]
fn an_eviction_inside_a_bar_changes_no_other_mark() {
    let mut visual = closed_lane();
    visual.min_unattributed_reduction = 0.0;
    visual.min_unattributed_pull_share = 0.0;
    let mut free = Book::new(20_000, 41, visual.clone());
    visual.max_history_runs = 300;
    let mut capped = Book::new(20_000, 41, visual);
    let (mut steps, mut capped_steps) = (Lcg(7), Lcg(7));
    let (mut inside, mut left) = (0, 0);
    for step in 0..150 {
        feed(&mut free, &mut steps, (1_000, 100));
        feed(&mut capped, &mut capped_steps, (1_000, 100));
        let to = free.session.bars.len();
        let wanted = ask(&free, (to.saturating_sub(3), to), MID);
        let (dots, events) = drawn(&mut free, &wanted);
        let (kept_dots, kept_events) = drawn(&mut capped, &wanted);
        let history = &capped.session.engine.history;
        let floor = (history.book_eviction()).map_or(0, |eviction| eviction.retained_from_ms);
        let events: Vec<_> = (events.into_iter())
            .filter(|event| event.timestamp_ms > floor)
            .collect();
        let kept_events: Vec<_> = (kept_events.into_iter())
            .filter(|event| event.timestamp_ms > floor)
            .collect();
        // Dots of a bar that lost prints are not drawn.
        let gone = |bar: &&Bar| {
            history
                .evicted_through_ms()
                .is_some_and(|lost| lost >= bar.open_time)
        };
        let bars = wanted.closed.iter().chain(&wanted.partial);
        let from = bars.clone().filter(gone).count() as f64 / bars.count() as f64;
        let dots: Vec<_> = dots.into_iter().filter(|dot| dot.x > from).collect();
        let name = format!("step {step}");
        assert_same(&kept_events, &events, &name);
        assert_same(&kept_dots, &dots, &name);
        let first = wanted.closed.first();
        inside += usize::from(first.is_some_and(|bar| floor > bar.open_time));
        left += events.len();
    }
    assert!(
        inside > 20 && left > 1_000,
        "{inside} evicted inside, {left}"
    );
}
