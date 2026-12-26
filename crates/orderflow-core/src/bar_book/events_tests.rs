use std::cell::Cell;

use quantick_engine::Side;
use quantick_engine::test_support::dec;
use quantick_orderbook::{BookCoverage, BookDelta, BookSide, BookSnapshot};

use super::super::bar_book_tests::{
    Event, config, depth, history, history_of, interleave, level, print, snapshot, span,
};
use super::super::{BarBook, BarBookCaps, BookState, bar_book, forming_book};
use super::*;
use crate::capture::CaptureConfig;
use crate::flow_read::{FlowReadEnd, FlowReadMeta, FlowWindow, Visit};
use crate::history::{BboStep, CoverageGap, LiquidityHistory, PRINTS_OFF, PrintGap};
use crate::interaction::LiquidityEvent;

fn asking(cap: usize) -> BarBookCaps {
    BarBookCaps {
        events: Some(cap),
        ..BarBookCaps::default()
    }
}

fn book_of(read: &dyn FlowRead, time: Range<i64>) -> BarBook {
    bar_book(read, time, span(), asking(MAX_BAR_EVENTS))
}

/// Each event as one line: time, stream, what it says, and `*` when tied.
fn lines(events: &BarEvents) -> Vec<String> {
    (events.entries.iter())
        .map(|event| {
            let said = match &event.kind {
                BarEventKind::Trade { id, .. } => format!("trade {id}"),
                BarEventKind::Depth { side, total } => {
                    let side = if *side == BookSide::Bid { "bid" } else { "ask" };
                    let total = total.map_or("left view".to_owned(), |total| total.to_string());
                    format!("{side} {} = {total}", event.price)
                }
            };
            let tied = if event.tied { " *" } else { "" };
            format!("{} {said}{tied}", event.time_ms)
        })
        .collect()
}

fn delta(id: u64, bids: &[(&str, &str)], asks: &[(&str, &str)]) -> BookDelta {
    let side = |levels: &[(&str, &str)]| levels.iter().map(|(p, q)| level(p, q)).collect();
    BookDelta::new(id, id, side(bids), side(asks))
}

/// Both streams run on to `at_ms`, outside every span.
fn advance(history: &mut LiquidityHistory, at_ms: i64, id: u64) {
    let far = delta(id, &[], &[("110", &id.to_string())]);
    history.apply_delta(at_ms, &far).unwrap();
    history.record_aggression(&print(id, at_ms, "110", Side::Buy));
}

#[test]
fn prints_and_depth_changes_merge_by_time_and_say_where_the_order_is_not_known() {
    let events = book_of(&history(), 180..350).events.unwrap();
    assert_eq!(
        lines(&events),
        [
            "200 trade 2 *",
            "200 bid 100 = 1 *",
            "250 trade 3",
            "300 ask 101 = 1",
        ]
    );
    assert_eq!((events.truncated, events.through_ms), (false, 349));
}

#[test]
fn the_list_is_the_same_for_every_arrival_order() {
    let orders = [
        vec![true; 5],
        vec![false; 4],
        vec![true, false, true, false, true, false],
        vec![false, true, false, true, false, true],
        vec![true, true, false, false, false, true],
    ];
    for time in [100..180, 180..350, 150..260, 300..450, 450..550] {
        let expected = book_of(&history(), time.clone());
        for order in &orders {
            let book = book_of(&history_of(&interleave(order)), time.clone());
            assert_eq!(book, expected, "{order:?} {time:?}");
        }
    }
}

#[test]
fn a_bucket_that_changed_twice_at_one_instant_keeps_the_books_own_order() {
    let depth = [
        Event::Snapshot(100),
        Event::Depth(200, delta(11, &[("100", "9")], &[("101", "0")])),
        Event::Depth(200, delta(12, &[("99", "7")], &[("101", "6")])),
        Event::Depth(200, delta(13, &[("100", "1")], &[("102", "0")])),
        Event::Depth(400, delta(14, &[], &[("110", "1")])),
    ];
    // Recorded with a higher id first: ids order the prints of an instant.
    let prints = [
        Event::Print(print(8, 200, "101", Side::Buy)),
        Event::Print(print(7, 200, "100", Side::Sell)),
        Event::Print(print(9, 400, "110", Side::Buy)),
    ];
    let first = |head: &[Event], tail: &[Event]| [head, tail].concat();
    for events in [first(&depth, &prints), first(&prints, &depth)] {
        let events = book_of(&history_of(&events), 150..300).events.unwrap();
        assert_eq!(
            lines(&events),
            [
                "200 trade 7 *",
                "200 trade 8 *",
                "200 bid 99 = 7 *",
                "200 bid 100 = 9 *",
                "200 bid 100 = 1 *",
                "200 ask 101 = 6 *",
                "200 ask 102 = 0 *",
            ]
        );
    }
}

#[test]
fn a_bucket_emptied_and_refilled_at_one_instant_is_its_last_total_if_it_moved() {
    let bid = |id, at_ms, size| Event::Depth(at_ms, delta(id, &[("100", size)], &[]));
    let events = [
        Event::Snapshot(100),
        bid(11, 150, "10"),
        bid(12, 200, "0"),
        bid(13, 200, "10"),
        bid(14, 250, "0"),
        bid(15, 250, "4"),
        Event::Print(print(1, 200, "100", Side::Sell)),
        Event::Print(print(2, 400, "110", Side::Buy)),
        Event::Depth(400, delta(16, &[], &[("110", "1")])),
    ];
    let history = history_of(&events);
    let expected = ["200 trade 1", "250 bid 100 = 4"];
    let whole = book_of(&history, 160..300).events.unwrap();
    assert_eq!(lines(&whole), expected, "no movement at 200, so no tie");
    let rest = forming_book(&history, 160..300, 200, &span(), MAX_BAR_EVENTS);
    assert_eq!(lines(&rest.events.unwrap()), expected, "read from 200 on");
}

#[test]
fn past_the_cap_the_first_by_time_are_kept_and_a_tie_with_a_cut_event_still_shows() {
    let whole = lines(&book_of(&history(), 180..350).events.unwrap());
    for cap in 0..=whole.len() {
        let events = bar_book(&history(), 180..350, span(), asking(cap))
            .events
            .unwrap();
        assert_eq!(lines(&events), whole[..cap], "cap {cap}");
        assert_eq!(events.truncated, cap < whole.len(), "cap {cap}");
    }
}

#[test]
fn a_bar_with_far_more_changes_than_the_cap_keeps_the_earliest() {
    let mut history = history_of(&depth()[..1]);
    for step in 0..500_i64 {
        let size = if step % 2 == 0 { "9" } else { "3" };
        let change = delta(11 + step as u64, &[("100", size)], &[]);
        history.apply_delta(200 + step, &change).unwrap();
    }
    advance(&mut history, 2_000, 511);
    let events = bar_book(&history, 150..1_000, span(), asking(20))
        .events
        .unwrap();
    let times: Vec<i64> = events.entries.iter().map(|event| event.time_ms).collect();
    assert_eq!(times, (200..220).collect::<Vec<_>>());
    assert!(events.truncated);
}

#[test]
fn a_level_that_slid_out_of_a_limited_ladder_is_not_an_emptied_one() {
    let mut history = LiquidityHistory::new(config());
    let ladder = BookSnapshot::new(
        10,
        vec![level("100", "3")],
        vec![level("101", "4"), level("102", "5")],
        BookCoverage::Window { levels_per_side: 2 },
    );
    history.install_snapshot(100, 1, ladder).unwrap();
    // The ask side stays full: 102 slid past its end as 100.5 came in.
    let slid = delta(11, &[], &[("100.5", "1"), ("102", "0")]);
    history.apply_delta(200, &slid).unwrap();
    // The side thins: 101 was reported empty.
    history
        .apply_delta(300, &delta(12, &[], &[("101", "0")]))
        .unwrap();
    history
        .apply_delta(500, &delta(13, &[("80", "1")], &[]))
        .unwrap();
    history.record_aggression(&print(1, 500, "110", Side::Buy));
    let events = book_of(&history, 150..400).events.unwrap();
    assert_eq!(
        lines(&events),
        [
            "200 ask 100 = 1",
            "200 ask 102 = left view",
            "300 ask 101 = 0"
        ]
    );
}

#[test]
fn the_book_at_the_open_is_never_an_event() {
    let at_snapshot = book_of(&history(), 100..180).events.unwrap();
    assert_eq!(lines(&at_snapshot), ["150 trade 1"], "a snapshot installs");

    // Bid 100 fell at 200, the open's own instant: `open` already holds it.
    let book = book_of(&history(), 200..260);
    assert_eq!(book.open.unwrap().bids[0].quantity, dec("1"));
    assert_eq!(
        lines(&book.events.unwrap()),
        ["200 trade 2 *", "250 trade 3"],
        "the print may have come before that fall or after it"
    );

    let mut history = LiquidityHistory::new(CaptureConfig {
        retention_ms: 1_000,
        ..config()
    });
    history.install_snapshot(100, 1, snapshot()).unwrap();
    advance(&mut history, 1_500, 11);
    let retained = book_of(&history, 511..1_400);
    assert_eq!(retained.state, BookState::Held);
    assert_eq!(
        retained.events.unwrap().entries,
        [],
        "retention moved the standing runs' start to 500"
    );
}

#[test]
fn events_are_unknown_unless_both_streams_were_recorded_for_the_whole_bar() {
    let quiet = book_of(&history(), 450..550);
    assert_eq!(quiet.events.unwrap().entries, [], "recorded, and nothing");

    let mut gap = history_of(&depth()[..2]);
    gap.mark_gap(250, "sequence_gap").unwrap();
    gap.install_snapshot(320, 2, snapshot()).unwrap();
    advance(&mut gap, 900, 11);

    let mut evicted = LiquidityHistory::new(CaptureConfig {
        retention_ms: 1_000,
        ..config()
    });
    evicted.install_snapshot(100, 1, snapshot()).unwrap();
    advance(&mut evicted, 5_000, 11);

    let mut prints_off = history_of(&depth()[..1]);
    prints_off.record_aggression(&print(1, 340, "101", Side::Buy));
    prints_off.stop_print_recording(341, PRINTS_OFF);
    advance(&mut prints_off, 900, 11);

    let mut short = history_of(&depth()[..2]);
    short.record_aggression(&print(1, 900, "101", Side::Buy));

    let unknown: [(&str, &LiquidityHistory, Range<i64>, BookState); 5] = [
        ("a book gap", &gap, 180..350, BookState::Gap),
        ("evicted", &evicted, 180..350, BookState::Evicted),
        ("no book yet", &history(), 50..90, BookState::Unrecorded),
        ("prints off", &prints_off, 180..350, BookState::Held),
        ("a late book", &short, 180..350, BookState::Observed),
    ];
    for (name, history, time, state) in unknown {
        let book = book_of(history, time);
        assert_eq!((book.events, book.state), (None, state), "{name}");
    }
    let before = book_of(&prints_off, 180..341);
    assert_eq!(before.gaps.len(), 1, "the gap is near the bar");
    assert!(before.events.is_some(), "but no print of the bar was lost");
}

/// Reads through to a history, counting the reads of each stream.
struct Counting {
    history: LiquidityHistory,
    resting: Cell<usize>,
    prints: Cell<usize>,
}

impl FlowRead for Counting {
    fn meta(&self) -> FlowReadMeta {
        self.history.meta()
    }
    fn resting(&self, window: FlowWindow, visit: &mut Visit<'_, LiquidityRun>) -> FlowReadEnd {
        self.resting.set(self.resting.get() + 1);
        self.history.resting(window, visit)
    }
    fn prints(&self, window: FlowWindow, visit: &mut Visit<'_, Aggression>) -> FlowReadEnd {
        self.prints.set(self.prints.get() + 1);
        self.history.prints(window, visit)
    }
    fn bbo_steps(&self, window: FlowWindow, visit: &mut Visit<'_, BboStep>) -> FlowReadEnd {
        self.history.bbo_steps(window, visit)
    }
    fn reductions(
        &self,
        window: FlowWindow,
        multiple: u32,
        visit: &mut Visit<'_, LiquidityEvent>,
    ) -> FlowReadEnd {
        self.history.reductions(window, multiple, visit)
    }
    fn gaps(&self, window: FlowWindow, visit: &mut Visit<'_, CoverageGap>) -> FlowReadEnd {
        self.history.gaps(window, visit)
    }
    fn print_gaps(&self, window: FlowWindow, visit: &mut Visit<'_, PrintGap>) -> FlowReadEnd {
        self.history.print_gaps(window, visit)
    }
}

#[test]
fn a_bar_nobody_asks_the_events_of_is_read_no_more_than_before() {
    let read = Counting {
        history: history(),
        resting: Cell::new(0),
        prints: Cell::new(0),
    };
    let without = bar_book(&read, 180..350, span(), BarBookCaps::default());
    assert_eq!(without.events, None);
    assert_eq!((read.resting.get(), read.prints.get()), (1, 0));
    let with = book_of(&read, 180..350);
    assert_eq!((read.resting.get(), read.prints.get()), (3, 1));
    let events = with.events.clone();
    assert_eq!(
        with,
        BarBook { events, ..without },
        "the facts are the same"
    );
}

#[test]
fn a_forming_bar_reads_as_far_as_both_streams_came_and_no_facts() {
    let mut history = history_of(&depth()[..3]);
    for (id, at_ms) in [(2, 200), (3, 250), (4, 400)] {
        history.record_aggression(&print(id, at_ms, "100", Side::Sell));
    }
    let read = |time, from_ms| forming_book(&history, time, from_ms, &span(), MAX_BAR_EVENTS);
    let whole = read(180..401, 180);
    assert_eq!((whole.state, whole.is_final), (BookState::Pending, false));
    assert_eq!((&whole.open, &whole.drops), (&None, &None));
    let events = whole.events.unwrap();
    assert_eq!(events.through_ms, 300, "the book has come no further");
    let all = lines(&events);
    assert_eq!(all.len(), 4);
    for (from_ms, skipped) in [(200, 0), (201, 2), (250, 2), (300, 3)] {
        let rest = read(180..401, from_ms).events.unwrap();
        assert_eq!(lines(&rest), all[skipped..], "from {from_ms}");
    }
    assert_eq!(read(350..401, 350).events, None, "nothing known yet");

    history.mark_gap(420, "sequence_gap").unwrap();
    let lost = forming_book(&history, 180..500, 180, &span(), MAX_BAR_EVENTS);
    assert_eq!((lost.state, lost.is_final), (BookState::Gap, false));
    assert_eq!(lost.events, None);
}

/// Thirty generated minutes: 40 buckets a side from 60 to 139, `touched` of
/// them moved every 100 ms by up to `swing` percent of a base size of 1,000,
/// and `trades` prints a second near the middle. Seeded, so always the same.
fn generated(touched: u64, swing: u64, trades: i64) -> LiquidityHistory {
    let mut seed = 7_u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let quote = |price: u64, size: u64| level(&price.to_string(), &size.to_string());
    let side = |from: u64| (from..from + 40).map(|price| quote(price, 1_000)).collect();
    let mut history = LiquidityHistory::new(config());
    let first = BookSnapshot::new(10, side(60), side(100), BookCoverage::Full);
    history.install_snapshot(0, 1, first).unwrap();
    let mut traded = 0;
    for step in 1..=18_000_i64 {
        let at_ms = step * 100;
        let (mut bids, mut asks) = (BTreeMap::new(), BTreeMap::new());
        for _ in 0..touched {
            let price = 60 + next(80);
            let size = 1_000 - swing * 10 + next(swing * 20 + 1);
            let side = if price < 100 { &mut bids } else { &mut asks };
            side.insert(price, quote(price, size));
        }
        let id = 10 + step as u64;
        let change = BookDelta::new(
            id,
            id,
            bids.into_values().collect(),
            asks.into_values().collect(),
        );
        history.apply_delta(at_ms, &change).unwrap();
        while traded < at_ms * trades / 1_000 {
            traded += 1;
            let price = (95 + next(10)).to_string();
            let stamp = traded * 1_000 / trades;
            history.record_aggression(&print(traded as u64, stamp, &price, Side::Buy));
        }
    }
    history
}

#[test]
#[ignore = "measurement; run by name with --release --nocapture"]
fn measure_events_per_bar_and_what_reading_them_costs() {
    let prices = dec("80")..=dec("119");
    let timed = |run: &mut dyn FnMut()| {
        let began = std::time::Instant::now();
        (0..20).for_each(|_| run());
        began.elapsed().as_secs_f64() * 1_000.0 / 20.0
    };
    for (name, touched, swing, trades) in [
        ("calm", 3, 15, 5),
        ("busy", 20, 50, 40),
        ("very busy", 60, 90, 200),
    ] {
        let history = generated(touched, swing, trades);
        for seconds in [5, 60, 300] {
            let open = 900_050;
            let time = open..open + seconds * 1_000;
            let read = |cap| bar_book(&history, time.clone(), prices.clone(), asking(cap));
            let all = read(usize::MAX / 4).events.unwrap().entries;
            let is_trade = |event: &&BarEvent| matches!(event.kind, BarEventKind::Trade { .. });
            let traded = all.iter().filter(is_trade).count();
            let without = timed(&mut || {
                let _ = bar_book(
                    &history,
                    time.clone(),
                    prices.clone(),
                    BarBookCaps::default(),
                );
            });
            let with = timed(&mut || {
                read(MAX_BAR_EVENTS);
            });
            let forming = |from_ms| forming_book(&history, time.clone(), from_ms, &prices, 4_096);
            let whole = timed(&mut || {
                forming(open);
            });
            let rest = timed(&mut || {
                forming(time.end - 100);
            });
            eprintln!(
                "{name}, {seconds} s bar: {traded} trades, {} depth changes; closed read {without:.2} ms without events, {with:.2} with; forming read {whole:.2} ms whole, {rest:.2} for its last 100 ms",
                all.len() - traded,
            );
        }
    }
}
