#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use quantick_backpressure::worker::test_threads::monotonic;
use quantick_engine::test_support::{dec, flat_bar};
use quantick_engine::{Bar, Side, Trade};
use quantick_orderbook::{BookCoverage, BookLevel as Level, BookSnapshot as Snapshot, DepthEvent};
use quantick_orderflow::bar_book::{BarBook, BarGap, BookLevels, RestingLevel};
use quantick_orderflow::book_worker::{BookCommand, BookWorker};

/// A bar from `open_ms` through `close_ms`, trading 99 to 102, its trade feed whole.
pub(super) fn bar(open_ms: i64, close_ms: i64) -> FootprintBar {
    let mut bar = FootprintBar::from(Bar {
        low: dec("99"),
        high: dec("102"),
        ..flat_bar(open_ms, close_ms)
    });
    bar.flow.gap = Some(false);
    bar
}

pub(super) fn closed(open_ms: i64) -> IndicatorCommand {
    IndicatorCommand::BarClosed(bar(open_ms, open_ms + 999))
}

fn partial() -> IndicatorCommand {
    IndicatorCommand::PartialUpdated {
        partial: Some(bar(9_000, 9_000)),
    }
}

fn book_of(command: &IndicatorCommand) -> &Book {
    match command {
        IndicatorCommand::BarClosed(bar) => &bar.flow.book,
        _ => panic!("not a closed bar"),
    }
}

fn state_of(command: &IndicatorCommand) -> BookState {
    match book_of(command) {
        Book::Given(book) => book.state,
        other => panic!("no facts: {other:?}"),
    }
}

pub(super) fn observed() -> BarBookAnswer {
    let levels = BookLevels {
        bids: vec![RestingLevel {
            price: dec("100"),
            quantity: dec("3"),
        }],
        asks: vec![],
    };
    BarBookAnswer {
        book: BarBook {
            state: core::BookState::Observed,
            is_final: true,
            observed_at_ms: Some(1_500),
            held_ms: None,
            precision: dec("0.1"),
            open: Some(levels.clone()),
            close: Some(levels),
            drops: Some(Vec::new()),
            events: None,
            gaps: Vec::new(),
            levels_truncated: false,
            drops_truncated: false,
        },
        bucket: dec("1"),
        book_clock_ms: Some(5_000),
    }
}

#[test]
fn a_pane_replays_its_bars_when_a_slot_starts_reading_more_of_the_book() {
    use BookJoin::{Ask, AskEvents, NoBook, Off};
    let replays = [
        (Off, NoBook),
        (Off, Ask),
        (Off, AskEvents),
        (Ask, AskEvents),
    ];
    for was in [Off, NoBook, Ask, AskEvents] {
        for mode in [Off, NoBook, Ask, AskEvents] {
            let expected = replays.contains(&(was, mode));
            assert_eq!(mode.replays_after(was), expected, "{was:?} to {mode:?}");
        }
    }
}

#[test]
fn a_pane_no_script_reads_the_book_of_waits_for_nothing() {
    let mut join = FlowJoin::default();
    let command = join.admit(closed(1_000)).expect("passes at once");
    assert_eq!(book_of(&command), &Book::NotGiven);
    assert!(join.take_asks().is_empty());
}

#[test]
fn a_feed_with_no_book_reads_none_at_once_without_asking() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::NoBook);
    let command = join.admit(closed(1_000)).expect("released at once");
    assert_eq!(state_of(&command), BookState::None);
    assert!(join.take_asks().is_empty(), "nobody is asked");
}

#[test]
fn the_pane_holds_its_closed_bar_and_whatever_follows_until_answered() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none(), "held for its facts");
    assert!(
        join.admit(partial()).is_none(),
        "the preview runs after its closed bar"
    );
    assert!(join.admit(partial()).is_none());
    assert_eq!(join.held(), 2, "the second preview folded into the first");
    let asks = join.take_asks();
    assert_eq!(asks.len(), 1);
    assert!(asks[0].settle, "a live closing bar waits for final facts");
    assert_eq!(asks[0].events, AskEvents::No, "no slot reads them");
    assert_eq!(asks[0].spans[0].time, 1_000..2_000);
    assert!(join.release().is_none(), "not answered yet");
    asks[0].reply.send(vec![observed()]);
    let first = join.release().expect("answered");
    assert_eq!(state_of(&first), BookState::Observed);
    assert!(matches!(
        join.release(),
        Some(IndicatorCommand::PartialUpdated { .. })
    ));
    assert!(join.release().is_none());
}

#[test]
fn two_bars_answered_out_of_order_are_released_in_order() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    assert!(join.admit(closed(2_000)).is_none());
    let asks = join.take_asks();
    asks[1].reply.send(vec![observed()]);
    assert!(join.release().is_none(), "the older bar runs first");
    asks[0].reply.send(vec![observed()]);
    let opens: Vec<i64> = std::iter::from_fn(|| join.release())
        .map(|command| match command {
            IndicatorCommand::BarClosed(bar) => bar.bar.open_time,
            _ => panic!("only bars"),
        })
        .collect();
    assert_eq!(opens, [1_000, 2_000]);
}

#[test]
fn a_channel_closed_unanswered_releases_the_bar_as_a_worker_down_gap() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    drop(join.take_asks());
    let command = join.release().expect("released at once");
    let Book::Given(book) = book_of(&command) else {
        panic!("facts expected");
    };
    assert_eq!(book.state, BookState::Gap);
    assert_eq!(book.gaps[0].reason, GapReason::WorkerDown);
    assert!(!book.is_final);
}

#[test]
fn a_hold_nobody_needs_any_more_is_released() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    let _asks = join.take_asks();
    join.set_mode(BookJoin::Off);
    let command = join.release().expect("no slot waits");
    assert_eq!(book_of(&command), &Book::NotGiven);
}

#[test]
fn a_rebuild_asks_once_for_every_bar_and_answers_its_forming_bar_pending() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    let rebuild = IndicatorCommand::Rebuild(
        vec![bar(1_000, 1_999), bar(2_000, 2_999)],
        Some(bar(3_000, 3_000)),
    );
    assert!(join.admit(rebuild).is_none());
    let asks = join.take_asks();
    assert_eq!(
        (asks.len(), asks[0].spans.len(), asks[0].settle),
        (1, 2, false)
    );
    asks[0].reply.send(vec![observed()]);
    let Some(IndicatorCommand::Rebuild(bars, partial)) = join.release() else {
        panic!("the rebuild goes");
    };
    assert!(matches!(&bars[0].flow.book, Book::Given(book) if book.state == BookState::Observed));
    assert!(
        matches!(&bars[1].flow.book, Book::Given(book) if book.state == BookState::Gap),
        "a bar the answer left out is never read as empty"
    );
    assert_eq!(partial.unwrap().flow.book, Book::NotGiven, "pending");
}

#[test]
fn the_stores_reasons_read_as_the_scripts_reason_set() {
    let gap = |stream, reason: &str| {
        super::gap(&BarGap {
            from_ms: 1,
            to_ms: None,
            stream,
            reason: reason.to_owned(),
        })
        .reason
    };
    let book = GapStream::Book;
    assert_eq!(gap(GapStream::Prints, "prints_off"), GapReason::PrintsOff);
    assert_eq!(gap(book, "snapshot_replaced"), GapReason::Snapshot);
    assert_eq!(gap(book, "snapshot_too_old"), GapReason::LostEvent);
    assert_eq!(gap(book, "sequence_gap"), GapReason::LostEvent);
    assert_eq!(gap(book, "delta_rejected"), GapReason::LostEvent);
    assert_eq!(gap(book, "orderbook_apply_error"), GapReason::LostEvent);
    assert_eq!(gap(book, "capture_disabled"), GapReason::Disconnect);
    assert_eq!(gap(book, "configuration_restart"), GapReason::Disconnect);
}

#[test]
fn the_levels_answer_for_the_bars_buckets_and_no_further_than_a_cut_side_kept() {
    let levels = BookLevels {
        bids: (0..MAX_BAR_LEVELS)
            .map(|n| RestingLevel {
                price: Decimal::from(140 - n as i64),
                quantity: Decimal::ONE,
            })
            .collect(),
        asks: vec![],
    };
    let prices = dec("99.5")..=dec("150.2");
    let whole = snapshot(&levels, false, dec("1"), &prices);
    assert_eq!(
        (whole.from, whole.to),
        (99.0, 151.0),
        "the buckets the range touches"
    );
    let cut = snapshot(&levels, true, dec("1"), &prices);
    assert_eq!(
        (cut.from, cut.to),
        (109.0, 151.0),
        "below the farthest kept bid is not known"
    );
}

/// A real book worker, its book synced at 999: bid 100 x 3.
pub(super) fn book_worker() -> (BookWorker, impl FnOnce() + Send + 'static) {
    let (worker, run) = BookWorker::prepared_for_test("BTCUSDT", monotonic());
    worker.send(BookCommand::SetEnabled {
        enabled: true,
        generation_floor: 10,
    });
    let level = |price: &str, quantity: &str| Level::new(dec(price), dec(quantity)).unwrap();
    worker.send(BookCommand::Depth {
        event: DepthEvent::Snapshot {
            symbol: "BTCUSDT".into(),
            generation: 10,
            observed_at_ms: 999,
            effective_at_ms: 999,
            price_step: Some(Decimal::ONE),
            snapshot: Snapshot::new(
                10,
                vec![level("100", "3")],
                vec![level("101", "4")],
                BookCoverage::Full,
            ),
        },
        received_at_ms: 999,
    });
    (worker, run)
}

/// The first bar's facts from a real book worker, its prints running to
/// 3,000 and its book, with `book_ticks`, too: an update far from the bar at
/// 2,500.
fn real_facts(book_ticks: bool) -> Arc<ScriptBook> {
    let (worker, run) = book_worker();
    std::thread::spawn(run);
    for at_ms in (1_000..=3_000).step_by(500) {
        worker.send(BookCommand::Trade(Trade {
            agg_id: at_ms as u64,
            timestamp_ms: at_ms,
            price: dec("100"),
            quantity: dec("1"),
            side: Side::Buy,
        }));
    }
    if book_ticks {
        let far = Level::new(dec("150"), dec("1")).unwrap();
        worker.send(BookCommand::Depth {
            event: DepthEvent::Update {
                symbol: "BTCUSDT".into(),
                generation: 10,
                event_time_ms: 2_500,
                delta: quantick_orderbook::BookDelta::new(11, 11, vec![], vec![far]),
            },
            received_at_ms: 2_500,
        });
    }
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    for ask in join.take_asks() {
        worker.send(BookCommand::BarBook(ask));
    }
    worker.flush();
    let command = join.release().expect("answered");
    match book_of(&command) {
        Book::Given(book) => Arc::clone(book),
        other => panic!("facts expected: {other:?}"),
    }
}

#[test]
fn a_closed_bar_reads_its_facts_from_a_real_book_worker() {
    let book = real_facts(true);
    assert_eq!(book.state, BookState::Held, "the bar's range never changed");
    let open = book.open.as_ref().expect("the book's clock passed the bar");
    let bid = BookLevel {
        price: 100.0,
        size: 3.0,
    };
    assert_eq!(
        (open.bids.as_slice(), open.from, open.to),
        ([bid].as_slice(), 99.0, 103.0)
    );
}

#[test]
fn a_book_whose_clock_never_reached_the_bar_reads_its_levels_null() {
    let book = real_facts(false);
    assert!(!book.is_final, "the tape's cap released it");
    assert_eq!(
        (&book.open, &book.close),
        (&None, &None),
        "never an empty book"
    );
}

#[test]
fn a_worker_that_is_gone_releases_the_bar_at_once() {
    let (worker, run) = book_worker();
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    for ask in join.take_asks() {
        worker.send(BookCommand::BarBook(ask));
    }
    drop(run);
    let command = join.release().expect("released at once");
    assert_eq!(state_of(&command), BookState::Gap);
}

#[test]
fn an_edit_queued_behind_a_held_bar_asks_to_settle_it_and_a_preview_does_not() {
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    assert!(join.admit(partial()).is_none());
    assert!(!join.take_settle(), "the market releases a preview's wait");
    assert!(
        join.admit(IndicatorCommand::Remove(crate::indicator_session::SlotId(
            1
        )))
        .is_none()
    );
    assert!(
        join.take_settle(),
        "the trader's edit never waits on the market"
    );
    assert!(!join.take_settle(), "asked once");
}

#[test]
fn a_bar_held_on_a_silent_market_is_answered_when_an_edit_settles_it() {
    let (worker, run) = book_worker();
    std::thread::spawn(run);
    let mut join = FlowJoin::default();
    join.set_mode(BookJoin::Ask);
    assert!(join.admit(closed(1_000)).is_none());
    for ask in join.take_asks() {
        worker.send(BookCommand::BarBook(ask));
    }
    worker.flush();
    assert!(
        join.release().is_none(),
        "both streams are silent: still held"
    );
    worker.send(BookCommand::SettleBarBooks);
    worker.flush();
    let command = join.release().expect("settled");
    let Book::Given(book) = book_of(&command) else {
        panic!("facts expected");
    };
    assert!(!book.is_final);
}

/// A closed bar's answer with a full list of events, half of them prints.
fn full_answer() -> BarBookAnswer {
    let entries = (0..core::MAX_BAR_EVENTS)
        .map(|n| core::BarEvent {
            time_ms: 1_000 + n as i64 / 5,
            price: Decimal::new(6_012_325 + n as i64, 2),
            tied: true,
            kind: if n % 2 == 0 {
                core::BarEventKind::Trade {
                    id: n as u64,
                    quantity: dec("0.125"),
                    side: Side::Buy,
                }
            } else {
                core::BarEventKind::Depth {
                    side: RestingSide::Ask,
                    total: Some(dec("12.375")),
                }
            },
        })
        .collect();
    let mut answer = observed();
    answer.book.events = Some(core::BarEvents {
        entries,
        truncated: true,
        through_ms: 1_999,
    });
    answer
}

#[test]
#[ignore = "measurement; run by name with --release --nocapture"]
fn measure_the_release_of_a_long_busy_history() {
    for bars in [36, 300, 1_000] {
        let (mut read, mut released) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            let mut join = FlowJoin::default();
            join.set_mode(BookJoin::AskEvents);
            let history = (0..bars).map(|n| bar(n * 1_000, n * 1_000 + 999)).collect();
            let rebuild = IndicatorCommand::Rebuild(history, None);
            assert!(join.admit(rebuild).is_none());
            let ask = join.take_asks().remove(0);
            let answer = full_answer();
            let began = std::time::Instant::now();
            ask.reply.send((0..bars).map(|_| answer.clone()));
            read.push(began.elapsed().as_secs_f64() * 1_000.0);
            let began = std::time::Instant::now();
            let command = join.release();
            released.push(began.elapsed().as_secs_f64() * 1_000.0);
            // Freed on the indicator worker, not here.
            assert!(command.is_some(), "answered");
        }
        read.sort_by(f64::total_cmp);
        released.sort_by(f64::total_cmp);
        let event = std::mem::size_of::<BookEvent>();
        let held = bars as usize * core::MAX_BAR_EVENTS * event / (1024 * 1024);
        eprintln!(
            "{bars} bars, {held} MiB of events: {:.0} ms on the book worker, then the UI thread's release {:.2} ms median, {:.2} worst",
            read[2], released[2], released[4]
        );
    }
}

#[test]
fn a_bar_with_no_events_carries_the_reason_the_store_gives() {
    let span = BarSpan {
        time: 1_000..2_000,
        prices: dec("99")..=dec("102"),
    };
    let prints_off = |from_ms, to_ms| BarGap {
        from_ms,
        to_ms: Some(to_ms),
        stream: GapStream::Prints,
        reason: "prints_off".to_owned(),
    };
    let missing = |state, gaps| {
        let mut answer = observed();
        (answer.book.state, answer.book.gaps) = (state, gaps);
        script_book(&answer, &span).events.unwrap_err()
    };
    let pending = EventsMissing::Book(BookState::Pending);
    assert_eq!(
        missing(core::BookState::Observed, vec![]),
        pending,
        "not reached yet"
    );
    let near = vec![prints_off(2_000, 2_100)];
    assert_eq!(
        missing(core::BookState::Held, near),
        pending,
        "a gap after the bar"
    );
    let inside = || vec![prints_off(1_900, 2_100)];
    assert_eq!(
        missing(core::BookState::Held, inside()),
        EventsMissing::PrintsOff
    );
    assert_eq!(
        missing(core::BookState::Evicted, inside()),
        EventsMissing::Book(BookState::Evicted),
        "the book's own reason first"
    );
}
