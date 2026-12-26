#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ops::Range;

use super::super::tests::{bar, book_worker, closed, observed};
use super::super::{BookJoin, FlowJoin, IndicatorCommand};
use super::*;
use quantick_engine::test_support::dec;
use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookDelta, BookLevel, DepthEvent};
use quantick_orderflow::bar_book::{self as core, BarBook, BarEvent, BarEventKind, BarEvents};
use quantick_orderflow::book_worker::{BarBookAnswer, BookCommand, BookWorker};

fn join() -> FlowJoin {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::AskEvents);
    join
}

/// The preview of the bar from `open_ms` through `last_ms`, as it leaves.
fn preview(join: &mut FlowJoin, open_ms: i64, last_ms: i64) -> Book {
    let command = IndicatorCommand::PartialUpdated {
        partial: Some(bar(open_ms, last_ms)),
    };
    given(join.admit(command).expect("a preview never waits"))
}

fn given(command: IndicatorCommand) -> Book {
    match command {
        IndicatorCommand::PartialUpdated { partial: Some(bar) }
        | IndicatorCommand::BarClosed(bar) => bar.flow.book,
        _ => panic!("neither a preview nor a closed bar"),
    }
}

/// The times a script reads in `book.events`; `None` for `null`.
fn times(book: &Book) -> Option<Vec<i64>> {
    let Book::Given(book) = book else {
        return None;
    };
    let events = book.events.as_ref().ok()?;
    Some(events.list.iter().map(|event| event.time_ms).collect())
}

/// An answer with one print at each of `times`, read through `through_ms`.
fn answer(times: impl IntoIterator<Item = i64>, through_ms: i64) -> Vec<BarBookAnswer> {
    let entries: Vec<_> = (times.into_iter())
        .map(|time_ms| BarEvent {
            time_ms,
            price: dec("100"),
            tied: false,
            kind: BarEventKind::Trade {
                id: time_ms as u64,
                quantity: dec("1"),
                side: Side::Buy,
            },
        })
        .collect();
    vec![BarBookAnswer {
        book: BarBook {
            events: Some(BarEvents {
                entries,
                truncated: false,
                through_ms,
            }),
            ..BarBook::pending()
        },
        ..observed()
    }]
}

/// The one ask due, which reads events from the instant it answers.
fn asked(join: &mut FlowJoin) -> (i64, BarBookAsk) {
    let mut asks = join.take_asks();
    assert_eq!(asks.len(), 1);
    let ask = asks.remove(0);
    assert!(!ask.settle, "answered as the facts stand");
    match ask.events {
        AskEvents::Forming { from_ms } => (from_ms, ask),
        other => panic!("a forming bar's events, not {other:?}"),
    }
}

#[test]
fn a_preview_goes_at_once_with_the_newest_answer_and_asks_for_the_rest() {
    let mut join = join();
    assert_eq!(times(&preview(&mut join, 1_000, 1_100)), None, "no answer");
    let (from_ms, first) = asked(&mut join);
    assert_eq!(from_ms, 1_000);

    assert_eq!(times(&preview(&mut join, 1_000, 1_200)), None);
    assert!(join.take_asks().is_empty(), "one ask in flight");

    first.reply.send(answer([1_000, 1_100], 1_100));
    let listed = preview(&mut join, 1_000, 1_300);
    assert_eq!(times(&listed), Some(vec![1_000, 1_100]));
    let (from_ms, second) = asked(&mut join);
    assert_eq!(from_ms, 1_100, "the last instant read is read again");
    second.reply.send(answer([1_100, 1_100, 1_300], 1_300));
    assert_eq!(
        times(&preview(&mut join, 1_000, 1_400)),
        Some(vec![1_000, 1_100, 1_100, 1_300]),
        "and replaced, never listed twice"
    );
}

#[test]
fn what_is_known_of_a_forming_bar_is_dropped_where_it_no_longer_answers() {
    let known = |join: &mut FlowJoin| {
        preview(join, 1_000, 1_100);
        asked(join).1.reply.send(answer([1_000], 1_100));
        assert_eq!(times(&preview(join, 1_000, 1_200)), Some(vec![1_000]));
        asked(join).1
    };

    let mut wider = join();
    let last = known(&mut wider);
    last.reply.send(answer([1_150], 1_200));
    let mut higher = bar(1_000, 1_300);
    higher.bar.high = dec("105");
    let command = IndicatorCommand::PartialUpdated {
        partial: Some(higher),
    };
    let before = given(wider.admit(command).unwrap());
    assert_eq!(times(&before), Some(vec![1_000, 1_150]), "still true");
    assert_eq!(asked(&mut wider).0, 1_000, "a new price: read whole again");

    let mut lost = join();
    let last = known(&mut lost);
    let mut gap = answer([], 0);
    gap[0].book.events = None;
    last.reply.send(gap);
    assert_eq!(times(&preview(&mut lost, 1_000, 1_300)), None, "a gap");
    assert_eq!(asked(&mut lost).0, 1_000);

    let mut gone = join();
    drop(known(&mut gone));
    assert_eq!(times(&preview(&mut gone, 1_000, 1_300)), None);

    let mut next = join();
    let _last = known(&mut next);
    assert!(next.admit(closed(1_000)).is_none());
    next.take_asks()[0].reply.send(vec![observed()]);
    assert!(next.release().is_some());
    let same_open = preview(&mut next, 1_000, 1_000);
    assert_eq!(times(&same_open), None, "another bar, same millisecond");
}

#[test]
fn an_answer_with_nothing_in_it_reads_unknown_and_a_full_one_is_asked_no_more() {
    let mut empty = join();
    preview(&mut empty, 1_000, 1_100);
    let (_, ask) = asked(&mut empty);
    ask.reply.send(answer([], 1_050));
    assert_eq!(times(&preview(&mut empty, 1_000, 1_200)), None);

    let mut full = join();
    preview(&mut full, 1_000, 9_000);
    let (_, ask) = asked(&mut full);
    ask.reply.send(answer(1_000..5_000, 5_000));
    preview(&mut full, 1_000, 9_000);
    let (_, ask) = asked(&mut full);
    ask.reply.send(answer(5_000..9_000, 9_000));
    let Book::Given(book) = preview(&mut full, 1_000, 9_100) else {
        panic!("events are known");
    };
    let events = book.events.as_ref().unwrap();
    assert_eq!(
        (events.list.len(), events.truncated),
        (MAX_BAR_EVENTS, true)
    );
    assert!(full.take_asks().is_empty(), "later events change nothing");
}

#[test]
fn only_a_pane_that_reads_events_asks_for_a_forming_bar() {
    for mode in [BookJoin::Off, BookJoin::NoBook, BookJoin::Ask] {
        let mut join = FlowJoin::default();
        join.set_mode(mode);
        let book = preview(&mut join, 1_000, 1_100);
        assert_eq!(book, Book::NotGiven, "{mode:?}");
        assert!(join.take_asks().is_empty(), "{mode:?}");
    }
}

#[test]
fn a_preview_held_between_two_closed_bars_says_nothing_of_the_bar_after_them() {
    let mut join = join();
    assert!(join.admit(closed(1_000)).is_none());
    let between = IndicatorCommand::PartialUpdated {
        partial: Some(bar(2_000, 2_000)),
    };
    assert!(join.admit(between).is_none());
    assert!(join.admit(closed(2_000)).is_none());
    let closing = join.take_asks();
    closing[0].reply.send(vec![observed()]);
    assert!(join.release().is_some(), "the first closed bar");
    assert!(join.release().is_some(), "the preview behind it");
    let (_, forming) = asked(&mut join);
    forming.reply.send(answer([2_000], 2_000));
    closing[1].reply.send(vec![observed()]);
    assert!(join.release().is_some(), "the second closed bar");
    assert_eq!(times(&preview(&mut join, 2_000, 2_000)), None);
}

/// A change of bid 100 at `at_ms`, a multiple of 100.
fn depth(worker: &BookWorker, at_ms: i64) {
    let id = (at_ms / 100) as u64 + 1;
    let size = if id.is_multiple_of(2) { "9" } else { "3" };
    let bid = BookLevel::new(dec("100"), dec(size)).unwrap();
    worker.send(BookCommand::Depth {
        event: DepthEvent::Update {
            symbol: "BTCUSDT".into(),
            generation: 10,
            event_time_ms: at_ms,
            delta: BookDelta::new(id, id, vec![bid], vec![]),
        },
        received_at_ms: at_ms,
    });
}

/// Prints and changes of bid 100 at every 100 ms of `time`, tied.
fn stream(worker: &BookWorker, time: Range<i64>) {
    for at_ms in time.step_by(100) {
        depth(worker, at_ms);
        worker.send(BookCommand::Trade(Trade {
            agg_id: (at_ms / 100) as u64 + 1,
            timestamp_ms: at_ms,
            price: dec("100"),
            quantity: dec("1"),
            side: Side::Sell,
        }));
    }
    worker.flush();
}

#[test]
fn the_closed_bar_replaces_what_its_previews_listed() {
    let (worker, run) = book_worker();
    std::thread::spawn(run);
    let mut join = join();
    let answered = |join: &mut FlowJoin| {
        for ask in join.take_asks() {
            worker.send(BookCommand::BarBook(ask));
        }
        worker.flush();
    };
    stream(&worker, 1_000..1_500);
    preview(&mut join, 1_000, 1_400);
    answered(&mut join);
    stream(&worker, 1_500..2_000);
    let early = preview(&mut join, 1_000, 1_900);
    assert_eq!(times(&early).unwrap().last(), Some(&1_400));
    answered(&mut join);
    let last = preview(&mut join, 1_000, 1_999);
    answered(&mut join);

    // A late print, stamped where the previews had already read.
    worker.send(BookCommand::Trade(Trade {
        agg_id: 7,
        timestamp_ms: 1_250,
        price: dec("101"),
        quantity: dec("1"),
        side: Side::Buy,
    }));
    stream(&worker, 2_000..2_600);
    assert!(join.admit(closed(1_000)).is_none(), "a closed bar waits");
    answered(&mut join);
    let whole = given(join.release().expect("final"));

    let (last, whole) = (times(&last).unwrap(), times(&whole).unwrap());
    // 10 prints and 9 changes: the one at the open is in `book.open`.
    assert_eq!((last.len(), last.contains(&1_250)), (19, false));
    assert_eq!((whole.len(), whole.contains(&1_250)), (20, true));
    assert!(matches!(preview(&mut join, 2_000, 2_100), Book::NotGiven));
}

/// `bar` where the trade feed says whether it lost prints in it.
fn heard(open_ms: i64, last_ms: i64, gap: Option<bool>) -> FootprintBar {
    let mut bar = bar(open_ms, last_ms);
    bar.flow.gap = gap;
    bar
}

#[test]
fn a_bar_the_trade_feed_lost_prints_in_lists_no_events_closed_or_forming() {
    let (worker, run) = book_worker();
    std::thread::spawn(run);
    // Depth never stops; no print from 1,300 to 1,700 reached anyone, and no
    // print gap says so: recording was on all along.
    stream(&worker, 1_000..1_300);
    for at_ms in (1_300..1_700).step_by(100) {
        depth(&worker, at_ms);
    }
    stream(&worker, 1_700..2_600);
    let mut join = join();
    let forming = |gap| IndicatorCommand::PartialUpdated {
        partial: Some(heard(1_000, 1_900, gap)),
    };
    let answered = |join: &mut FlowJoin| {
        for ask in join.take_asks() {
            worker.send(BookCommand::BarBook(ask));
        }
        worker.flush();
    };
    join.admit(forming(Some(false)));
    answered(&mut join);
    let whole = given(join.admit(forming(Some(false))).expect("never waits"));
    assert!(times(&whole).is_some(), "as far as the feed has said");
    answered(&mut join);
    let reasons = [
        (Some(true), EventsMissing::TradesLost),
        (None, EventsMissing::TradesUnknown),
    ];
    for (gap, missing) in reasons {
        let lost = given(join.admit(forming(gap)).expect("never waits"));
        assert_eq!(times(&lost), None, "forming, {gap:?}");
        assert_eq!(facts(&lost), forming_facts(Err(missing)));
        assert!(join.take_asks().is_empty(), "there is nothing to read");
    }

    let mut closed = |gap| {
        let bar = heard(1_000, 1_999, gap);
        let closed = IndicatorCommand::BarClosed(bar);
        assert!(join.admit(closed).is_none());
        answered(&mut join);
        facts(&given(join.release().expect("final")))
    };
    let whole = closed(Some(false));
    assert!(whole.events.is_ok() && whole.is_final && whole.gaps.is_empty());
    for (gap, missing) in reasons {
        let expected = ScriptBook {
            events: Err(missing),
            ..whole.clone()
        };
        assert_eq!(closed(gap), expected, "closed, {gap:?}: nothing else moves");
    }
}

fn facts(book: &Book) -> ScriptBook {
    match book {
        Book::Given(book) => ScriptBook::clone(book),
        other => panic!("facts expected: {other:?}"),
    }
}

/// All a forming bar may carry beside its events.
fn forming_facts(events: Result<BookEvents, EventsMissing>) -> ScriptBook {
    ScriptBook {
        events: events.map(Arc::new),
        ..ScriptBook::state_only(BookState::Pending, false)
    }
}

#[test]
fn a_forming_bar_with_no_book_to_read_says_so_in_its_events_alone() {
    let mut join = join();
    preview(&mut join, 1_000, 1_100);
    let (_, ask) = asked(&mut join);
    let mut gap = answer([], 0);
    gap[0].book = BarBook {
        state: core::BookState::Gap,
        gaps: vec![core::BarGap {
            from_ms: 1_050,
            to_ms: None,
            stream: core::GapStream::Book,
            reason: "sequence_gap".to_owned(),
        }],
        events: None,
        ..BarBook::pending()
    };
    ask.reply.send(gap);
    let read = facts(&preview(&mut join, 1_000, 1_200));
    let missing = EventsMissing::Book(BookState::Gap);
    assert_eq!(read, forming_facts(Err(missing)));
}

#[test]
fn a_gap_reported_after_the_bar_closed_takes_its_events_when_the_bars_replay() {
    let mut join = join();
    let mut replayed = |gap| {
        let bars = vec![heard(1_000, 1_999, gap), heard(2_000, 2_999, Some(false))];
        let rebuild = IndicatorCommand::Rebuild(bars, None);
        assert!(join.admit(rebuild).is_none());
        let listed = || answer([1_000], 1_999).remove(0);
        join.take_asks()[0].reply.send([listed(), listed()]);
        let Some(IndicatorCommand::Rebuild(bars, _)) = join.release() else {
            panic!("the rebuild goes");
        };
        (bars.iter().map(|bar| times(&bar.flow.book))).collect::<Vec<_>>()
    };
    let listed = || Some(vec![1_000]);
    assert_eq!(replayed(Some(false)), [listed(), listed()]);
    assert_eq!(replayed(Some(true)), [None, listed()]);
}
