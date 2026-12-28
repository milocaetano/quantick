use quantick_engine::test_support::dec;
use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSide, BookSnapshot};
use rust_decimal::Decimal;

use super::*;
use crate::capture::CaptureConfig;
use crate::history::{LiquidityHistory, PRINTS_OFF};

pub(super) fn level(price: &str, quantity: &str) -> BookLevel {
    BookLevel::new(dec(price), dec(quantity)).unwrap()
}

pub(super) fn config() -> CaptureConfig {
    CaptureConfig {
        price_grouping: Decimal::ONE,
        liquidity_correlation_ms: 10,
        ..CaptureConfig::default()
    }
}

pub(super) fn print(agg_id: u64, timestamp_ms: i64, price: &str, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: dec(price),
        quantity: dec("2"),
        side,
    }
}

pub(super) fn snapshot() -> BookSnapshot {
    BookSnapshot::new(
        10,
        vec![level("99", "2"), level("100", "3")],
        vec![level("101", "4"), level("102", "5")],
        BookCoverage::Full,
    )
}

/// One stream's event, at its own event time.
#[derive(Clone)]
pub(super) enum Event {
    Snapshot(i64),
    Depth(i64, BookDelta),
    Print(Trade),
}

/// The depth stream: the snapshot at 100, then bid 100 falls 3 -> 1 at 200, ask
/// 101 falls 4 -> 1 at 300, bid 99 grows 2 -> 8 at 400, and ask 110 (outside
/// every span) appears at 700.
pub(super) fn depth() -> Vec<Event> {
    let delta = |id, bids, asks| BookDelta::new(id, id, bids, asks);
    vec![
        Event::Snapshot(100),
        Event::Depth(200, delta(11, vec![level("100", "1")], vec![])),
        Event::Depth(300, delta(12, vec![], vec![level("101", "1")])),
        Event::Depth(400, delta(13, vec![level("99", "8")], vec![])),
        Event::Depth(700, delta(14, vec![], vec![level("110", "1")])),
    ]
}

/// The tape: a sell print at bid 100 at 200 (beside its fall), a buy print
/// at ask 101 50 ms before its fall at 300 (outside the 10 ms window), and
/// a print at 700 that carries the tape clock.
fn prints() -> Vec<Event> {
    vec![
        Event::Print(print(1, 150, "101", Side::Buy)),
        Event::Print(print(2, 200, "100", Side::Sell)),
        Event::Print(print(3, 250, "101", Side::Buy)),
        Event::Print(print(4, 700, "110", Side::Buy)),
    ]
}

fn apply(history: &mut LiquidityHistory, event: &Event) {
    match event {
        Event::Snapshot(at_ms) => history.install_snapshot(*at_ms, 1, snapshot()).unwrap(),
        Event::Depth(at_ms, delta) => {
            history.apply_delta(*at_ms, delta).unwrap();
        }
        Event::Print(trade) => history.record_aggression(trade),
    }
}

/// `events` in the order given.
pub(super) fn history_of(events: &[Event]) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config());
    for event in events {
        apply(&mut history, event);
    }
    history
}

/// Depth first at each instant, then prints: the base fixture.
pub(super) fn history() -> LiquidityHistory {
    let mut events = depth();
    events.extend(prints());
    events.sort_by_key(|event| match event {
        Event::Snapshot(at_ms) | Event::Depth(at_ms, _) => (*at_ms, 0),
        Event::Print(trade) => (trade.timestamp_ms, 1),
    });
    history_of(&events)
}

pub(super) fn span() -> std::ops::RangeInclusive<Decimal> {
    dec("99")..=dec("102")
}

fn levels(pairs: &[(&str, &str)]) -> Vec<RestingLevel> {
    pairs
        .iter()
        .map(|(price, quantity)| RestingLevel {
            price: dec(price),
            quantity: dec(quantity),
        })
        .collect()
}

fn drop_at(
    time_ms: i64,
    price: &str,
    side: BookSide,
    before: &str,
    after: &str,
    evidence: DropEvidence,
) -> BookDrop {
    BookDrop {
        time_ms,
        price: dec(price),
        side,
        before: dec(before),
        after: dec(after),
        evidence,
    }
}

#[test]
fn a_bar_whose_span_changed_is_observed_with_both_books_and_labelled_drops() {
    let history = history();
    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert_eq!(
        book,
        BarBook {
            state: BookState::Observed,
            is_final: true,
            observed_at_ms: Some(300),
            held_ms: None,
            precision: dec("0.1"),
            open: Some(BookLevels {
                bids: levels(&[("100", "3"), ("99", "2")]),
                asks: levels(&[("101", "4"), ("102", "5")]),
            }),
            close: Some(BookLevels {
                bids: levels(&[("100", "1"), ("99", "2")]),
                asks: levels(&[("101", "1"), ("102", "5")]),
            }),
            drops: Some(vec![
                drop_at(
                    200,
                    "100",
                    BookSide::Bid,
                    "3",
                    "1",
                    DropEvidence::WithTrades
                ),
                drop_at(300, "101", BookSide::Ask, "4", "1", DropEvidence::DepthOnly),
            ]),
            events: None,
            gaps: Vec::new(),
            levels_truncated: false,
            drops_truncated: false,
        }
    );
}

#[test]
fn a_bar_with_no_change_in_its_span_is_held_as_of_the_last_change_before_it() {
    let history = history();
    let book = bar_book(&history, 450..550, span(), BarBookCaps::default());
    let still = BookLevels {
        bids: levels(&[("100", "1"), ("99", "8")]),
        asks: levels(&[("101", "1"), ("102", "5")]),
    };
    assert_eq!(book.state, BookState::Held);
    assert!(book.is_final);
    assert_eq!(book.observed_at_ms, Some(400), "bid 99 last changed at 400");
    assert_eq!(book.held_ms, Some(150), "held from 400 to the close at 550");
    assert_eq!(book.open.as_ref(), Some(&still));
    assert_eq!(book.close.as_ref(), Some(&still));
    assert_eq!(
        book.drops,
        Some(Vec::new()),
        "a synced span with no fall has no drops"
    );
}

#[test]
fn a_change_outside_the_span_leaves_the_bar_held() {
    let history = history();
    let book = bar_book(&history, 650..750, span(), BarBookCaps::default());
    assert_eq!(book.state, BookState::Held, "ask 110 appeared at 700");
    assert!(!book.is_final, "the streams reach 700, not 760");
}

#[test]
fn a_gap_inside_the_bar_reads_gap_with_no_values() {
    let mut history = history_of(&depth()[..2]);
    history.mark_gap(250, "sequence_gap").unwrap();
    history.install_snapshot(320, 2, snapshot()).unwrap();
    history.record_aggression(&print(9, 900, "101", Side::Buy));
    history
        .apply_delta(
            900,
            &BookDelta::new(11, 11, vec![], vec![level("110", "1")]),
        )
        .unwrap();

    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert_eq!(
        book,
        BarBook {
            state: BookState::Gap,
            is_final: true,
            observed_at_ms: None,
            held_ms: None,
            precision: dec("0.1"),
            open: None,
            close: None,
            drops: None,
            events: None,
            gaps: vec![BarGap {
                from_ms: 250,
                to_ms: Some(320),
                stream: GapStream::Book,
                reason: "sequence_gap".to_owned(),
            }],
            levels_truncated: false,
            drops_truncated: false,
        }
    );
    let after = bar_book(&history, 400..500, span(), BarBookCaps::default());
    assert_eq!(after.state, BookState::Held, "the new generation is synced");
    assert_eq!(after.observed_at_ms, Some(320));
}

#[test]
fn a_gap_still_open_at_the_bar_reads_gap() {
    let mut history = history_of(&depth()[..1]);
    history.mark_gap(150, "transport_closed").unwrap();
    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert_eq!(book.state, BookState::Gap);
    assert_eq!(book.gaps[0].to_ms, None);
    assert!(!book.is_final);
}

#[test]
fn a_bar_whose_book_retention_removed_reads_evicted() {
    let mut history = LiquidityHistory::new(CaptureConfig {
        retention_ms: 1_000,
        ..config()
    });
    for event in depth() {
        apply(&mut history, &event);
    }
    history
        .apply_delta(
            5_000,
            &BookDelta::new(15, 15, vec![], vec![level("111", "1")]),
        )
        .unwrap();

    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert_eq!(book.state, BookState::Evicted);
    assert!(book.is_final, "an evicted book never returns");
    assert_eq!((book.open, book.drops), (None, None));
    let earlier = bar_book(&history, 20..90, span(), BarBookCaps::default());
    assert_eq!(
        earlier.state,
        BookState::Unrecorded,
        "before the first book, never evicted"
    );
}

#[test]
fn a_bar_before_the_book_began_reads_unrecorded() {
    let mut history = LiquidityHistory::new(config());
    let empty = bar_book(&history, 0..50, span(), BarBookCaps::default());
    assert_eq!(empty.state, BookState::Unrecorded);
    assert!(!empty.is_final, "a book may still begin");

    history.record_aggression(&print(1, 20, "100", Side::Sell));
    history.install_snapshot(100, 1, snapshot()).unwrap();
    let before = bar_book(&history, 30..60, span(), BarBookCaps::default());
    assert_eq!(
        before.state,
        BookState::Unrecorded,
        "only prints were recorded"
    );
    assert!(before.is_final, "nothing is recorded before the first book");
    let straddling = bar_book(&history, 60..150, span(), BarBookCaps::default());
    assert_eq!(
        straddling.state,
        BookState::Unrecorded,
        "its open has no book"
    );
}

#[test]
fn the_states_no_store_decides_have_their_own_answers() {
    let none = BarBook::none();
    assert_eq!((none.state, none.is_final), (BookState::None, true));
    let pending = BarBook::pending();
    assert_eq!(
        (pending.state, pending.is_final),
        (BookState::Pending, false)
    );
    for book in [none, pending] {
        assert_eq!((book.open, book.close, book.drops), (None, None, None));
    }
}

#[test]
fn a_bar_is_final_only_once_both_streams_pass_its_close_plus_the_window() {
    let mut history = history_of(&depth()[..3]);
    history.record_aggression(&print(2, 200, "100", Side::Sell));
    let advance = |history: &mut LiquidityHistory, book_ms: i64, print_ms: i64, id: u64| {
        let delta = BookDelta::new(id, id, vec![], vec![level("110", &id.to_string())]);
        history.apply_delta(book_ms, &delta).unwrap();
        history.record_aggression(&print(id, print_ms, "110", Side::Buy));
    };
    let is_final = |history: &LiquidityHistory| {
        bar_book(history, 180..350, span(), BarBookCaps::default()).is_final
    };

    advance(&mut history, 359, 359, 13);
    assert!(!is_final(&history), "359 is inside close 350 plus 10 ms");
    advance(&mut history, 400, 359, 14);
    assert!(!is_final(&history), "the tape has not passed it");
    advance(&mut history, 400, 360, 15);
    assert!(is_final(&history), "both streams reach 360");
}

/// Merge the two streams, each in its own time order, by `pattern`: true
/// takes the next depth event, false the next print, the rest after.
pub(super) fn interleave(pattern: &[bool]) -> Vec<Event> {
    let (mut depth, mut prints) = (depth().into_iter(), prints().into_iter());
    let mut events = Vec::new();
    for take_depth in pattern {
        let next = if *take_depth {
            depth.next()
        } else {
            prints.next()
        };
        events.extend(next);
    }
    events.extend(depth);
    events.extend(prints);
    events
}

#[test]
fn final_facts_are_the_same_for_every_arrival_order() {
    let orders = [
        vec![true; 5],
        vec![false; 4],
        vec![true, false, true, false, true, false],
        vec![false, true, false, true, false, true],
        vec![false, false, true, true, false, true],
        vec![true, true, false, false, false, true],
    ];
    let spans = [100..180, 180..350, 150..260, 300..450, 450..550];
    let expected: Vec<_> = spans
        .iter()
        .map(|time| bar_book(&history(), time.clone(), span(), BarBookCaps::default()))
        .collect();
    assert!(expected.iter().all(|book| book.is_final));
    for order in orders {
        let history = history_of(&interleave(&order));
        for (time, expected) in spans.iter().zip(&expected) {
            let book = bar_book(&history, time.clone(), span(), BarBookCaps::default());
            assert_eq!(&book, expected, "{order:?} {time:?}");
        }
    }
}

#[test]
fn a_drop_near_unrecorded_prints_has_unknown_evidence() {
    let mut history = history_of(&depth()[..1]);
    history.record_aggression(&print(1, 150, "101", Side::Buy));
    history.stop_print_recording(190, PRINTS_OFF);
    for event in &depth()[1..3] {
        apply(&mut history, event);
    }
    history.resume_print_recording(260);
    history
        .apply_delta(
            700,
            &BookDelta::new(13, 13, vec![], vec![level("110", "1")]),
        )
        .unwrap();
    history.record_aggression(&print(4, 700, "110", Side::Buy));

    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert_eq!(book.state, BookState::Observed, "the book itself is whole");
    let evidence: Vec<_> = book
        .drops
        .unwrap()
        .iter()
        .map(|drop| drop.evidence)
        .collect();
    assert_eq!(
        evidence,
        [DropEvidence::Unknown, DropEvidence::DepthOnly],
        "the gap opens past the print at 150 and holds the fall at 200; the one at 300 is 40 ms past it"
    );
    assert_eq!(
        book.gaps,
        [BarGap {
            from_ms: 151,
            to_ms: Some(260),
            stream: GapStream::Prints,
            reason: PRINTS_OFF.to_owned(),
        }]
    );
}

#[test]
fn stopped_print_recording_leaves_the_book_to_decide_final() {
    let mut history = history_of(&depth()[..1]);
    history.stop_print_recording(150, PRINTS_OFF);
    for event in &depth()[1..] {
        apply(&mut history, event);
    }
    let book = bar_book(&history, 180..350, span(), BarBookCaps::default());
    assert!(book.is_final, "no print can arrive, the book reached 700");
    assert!(
        book.drops
            .unwrap()
            .iter()
            .all(|drop| drop.evidence == DropEvidence::Unknown),
        "never depth_only: the tape was not watched"
    );
    assert_eq!(book.gaps[0].to_ms, None);
}

#[test]
fn levels_past_the_cap_keep_those_nearest_the_touch() {
    let mut history = LiquidityHistory::new(config());
    let side = |prices: std::ops::Range<i64>| -> Vec<BookLevel> {
        prices
            .map(|price| BookLevel::new(price.into(), Decimal::ONE).unwrap())
            .collect()
    };
    let deep = BookSnapshot::new(1, side(60..100), side(101..141), BookCoverage::Full);
    history.install_snapshot(100, 1, deep).unwrap();
    let far = BookDelta::new(2, 2, vec![], vec![level("200", "1")]);
    history.apply_delta(150, &far).unwrap();
    let book = bar_book(
        &history,
        300..400,
        dec("50")..=dec("150"),
        BarBookCaps::default(),
    );
    assert_eq!(book.state, BookState::Held);
    assert!(!book.is_final, "the book stopped at 150, before the open");
    assert_eq!(book.observed_at_ms, Some(100));
    let open = book.open.unwrap();
    assert!(book.levels_truncated);
    assert_eq!(open.bids.len(), MAX_BAR_LEVELS);
    assert_eq!(
        (open.bids[0].price, open.bids[31].price),
        (dec("99"), dec("68"))
    );
    assert_eq!(
        (open.asks[0].price, open.asks[31].price),
        (dec("101"), dec("132"))
    );
}

#[test]
fn drops_past_the_cap_keep_the_first_by_time() {
    let caps = BarBookCaps {
        drops: 1,
        ..BarBookCaps::default()
    };
    let book = bar_book(&history(), 180..350, span(), caps);
    assert!(book.drops_truncated);
    assert_eq!(book.drops.unwrap()[0].time_ms, 200);
}

#[test]
fn the_span_bounds_levels_and_drops() {
    let book = bar_book(
        &history(),
        180..350,
        dec("100")..=dec("100"),
        BarBookCaps::default(),
    );
    let close = book.close.unwrap();
    assert_eq!(close.bids, levels(&[("100", "1")]));
    assert!(close.asks.is_empty());
    assert_eq!(book.drops.unwrap().len(), 1, "only bid 100's fall");
}

/// `depth()` under a 1 s retention, then ask 111 at 1,205: the book is kept
/// from 205, and its reductions from 206.
fn retained_from_205() -> LiquidityHistory {
    let mut history = LiquidityHistory::new(CaptureConfig {
        retention_ms: 1_000,
        ..config()
    });
    for event in depth() {
        apply(&mut history, &event);
    }
    let delta = BookDelta::new(15, 15, vec![], vec![level("111", "1")]);
    history.apply_delta(1_205, &delta).unwrap();
    history
}

#[test]
fn a_bar_whose_correlation_window_reaches_below_the_floor_reads_evicted() {
    let history = retained_from_205();
    let reaching = bar_book(&history, 210..350, span(), BarBookCaps::default());
    assert_eq!(
        reaching.state,
        BookState::Evicted,
        "prints that labelled its drops may be gone"
    );
    let inside = bar_book(&history, 216..350, span(), BarBookCaps::default());
    assert_eq!(inside.state, BookState::Observed);
}

#[test]
fn a_hold_since_before_the_floor_has_no_observed_time() {
    let history = retained_from_205();
    let book = bar_book(
        &history,
        1_100..1_150,
        dec("102")..=dec("102"),
        BarBookCaps::default(),
    );
    assert_eq!(book.state, BookState::Held);
    assert_eq!(
        (book.observed_at_ms, book.held_ms),
        (None, None),
        "ask 102 rested since 100; retention moved its start to the floor"
    );
}

#[test]
fn a_gap_that_ended_at_the_open_leaves_the_bar_synced() {
    let mut history = history_of(&depth()[..2]);
    history.mark_gap(250, "sequence_gap").unwrap();
    history.install_snapshot(320, 2, snapshot()).unwrap();
    let book = bar_book(&history, 320..400, span(), BarBookCaps::default());
    assert_ne!(book.state, BookState::Gap);
    assert!(book.gaps.is_empty());
}

#[test]
fn a_span_wider_than_one_page_is_read_whole() {
    let mut history = LiquidityHistory::new(config());
    let bids = (1..=5_000)
        .map(|price: i64| BookLevel::new(price.into(), Decimal::ONE).unwrap())
        .collect();
    let deep = BookSnapshot::new(1, bids, vec![], BookCoverage::Full);
    history.install_snapshot(100, 1, deep).unwrap();
    let far = BookDelta::new(2, 2, vec![], vec![level("9000", "1")]);
    history.apply_delta(150, &far).unwrap();
    let caps = BarBookCaps {
        levels_per_side: 10_000,
        ..BarBookCaps::default()
    };
    let book = bar_book(&history, 300..400, dec("0")..=dec("6000"), caps);
    let bids = book.open.unwrap().bids;
    let expected: Vec<_> = (1..=5_000).rev().map(Decimal::from).collect();
    assert_eq!(
        bids.iter().map(|level| level.price).collect::<Vec<_>>(),
        expected,
        "every page read once, none repeated"
    );
    assert!(!book.levels_truncated);
}

#[test]
fn a_drop_near_where_recording_began_has_unknown_evidence() {
    let book = bar_book(&history(), 100..250, span(), BarBookCaps::default());
    assert_eq!(book.state, BookState::Observed, "the book was recorded");
    let evidence: Vec<_> = book
        .drops
        .unwrap()
        .iter()
        .map(|drop| drop.evidence)
        .collect();
    assert_eq!(
        evidence,
        [DropEvidence::WithTrades],
        "200 is past the window"
    );

    let mut history = history_of(&depth()[..1]);
    history
        .apply_delta(
            105,
            &BookDelta::new(11, 11, vec![level("100", "1")], vec![]),
        )
        .unwrap();
    history.record_aggression(&print(9, 900, "110", Side::Buy));
    let book = bar_book(&history, 100..200, span(), BarBookCaps::default());
    assert_eq!(
        book.drops.unwrap()[0].evidence,
        DropEvidence::Unknown,
        "prints before 100 were never recorded"
    );
}
