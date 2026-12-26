//! [`BookCommand::BarBook`] on a running worker: every ask answered on its
//! own channel, a closing bar held until final within the cap, and prints
//! recorded for the drop labels while a script reads the book.

use super::*;
use quantick_backpressure::worker::test_threads::monotonic;
use quantick_engine::Side;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use quantick_orderflow_core::bar_book::{BarBook, BookState, DropEvidence, GapStream};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

fn print(agg_id: u64, timestamp_ms: i64, price: i64, side: Side) -> BookCommand {
    BookCommand::Trade(Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side,
    })
}

thread_local! {
    /// The next update id this test's book expects, after the snapshot's.
    static NEXT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(11) };
}

/// The next book update, in sequence.
fn update(at_ms: i64, bids: Vec<BookLevel>, asks: Vec<BookLevel>) -> BookCommand {
    let id = NEXT_ID.replace(NEXT_ID.get() + 1);
    depth(id, at_ms, bids, asks)
}

fn depth(id: u64, at_ms: i64, bids: Vec<BookLevel>, asks: Vec<BookLevel>) -> BookCommand {
    BookCommand::Depth {
        event: DepthEvent::Update {
            symbol: "BTCUSDT".into(),
            generation: 10,
            event_time_ms: at_ms,
            delta: BookDelta::new(id, id, bids, asks),
        },
        received_at_ms: at_ms,
    }
}

/// Every layer off: nothing is drawn, so only a script asks for prints.
fn dark(script_demand: bool) -> HeatmapConfig {
    HeatmapConfig {
        show_depth: false,
        show_aggressions: false,
        live_lane: crate::LiveLaneStyle {
            enabled: false,
            ..Default::default()
        },
        script_demand,
        ..Default::default()
    }
}

/// A worker under `config`, its book synced at 999: bids 99 x 2 and
/// 100 x 3, asks 101 x 4 and 102 x 5. Its thread starts only when the test
/// says, so every command sent before lands in one cycle.
fn worker(config: HeatmapConfig) -> (BookWorker, impl FnOnce() + Send + 'static) {
    let (worker, run) = BookWorker::prepared_for_test("BTCUSDT", monotonic());
    worker.send(BookCommand::SetEnabled {
        enabled: true,
        generation_floor: 10,
    });
    worker.send(BookCommand::ApplyVisualConfig(Box::new(config)));
    worker.send(BookCommand::Depth {
        event: DepthEvent::Snapshot {
            symbol: "BTCUSDT".into(),
            generation: 10,
            observed_at_ms: 999,
            effective_at_ms: 999,
            price_step: Some(Decimal::ONE),
            snapshot: BookSnapshot::new(
                10,
                vec![level(99, 2), level(100, 3)],
                vec![level(101, 4), level(102, 5)],
                BookCoverage::Full,
            ),
        },
        received_at_ms: 999,
    });
    (worker, run)
}

fn ask(time: std::ops::Range<i64>, settle: bool) -> (BookCommand, Receiver<Vec<BarBookAnswer>>) {
    let (reply, answer) = channel();
    let spans = vec![BarSpan {
        time,
        prices: Decimal::from(99)..=Decimal::from(102),
    }];
    let command = BookCommand::BarBook(BarBookAsk {
        spans,
        events: AskEvents::No,
        settle,
        // An asker that left wants no answer.
        reply: Reply::new(move |answers| drop(reply.send(answers.collect()))),
    });
    (command, answer)
}

fn book(answer: &Receiver<Vec<BarBookAnswer>>) -> Option<BarBook> {
    match answer.try_recv() {
        Ok(mut answers) => Some(answers.remove(0).book),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => panic!("the worker dropped an ask unanswered"),
    }
}

/// Both streams through `to_ms` in steps of 100 ms from `from_ms`.
fn both_streams(worker: &BookWorker, from_ms: i64, to_ms: i64) {
    for (n, at_ms) in (from_ms..=to_ms).step_by(100).enumerate() {
        let id = 100 + at_ms as u64;
        worker.send(update(at_ms, vec![], vec![level(102, 5 + (n as i64 % 3))]));
        worker.send(print(id, at_ms, 101, Side::Buy));
    }
}

#[test]
fn two_bars_closing_in_one_cycle_both_get_their_answer() {
    let (worker, run) = worker(HeatmapConfig::default());
    both_streams(&worker, 1_000, 3_400);
    let (first, first_answer) = ask(1_000..2_000, true);
    let (second, second_answer) = ask(2_000..3_000, true);
    worker.send(first);
    worker.send(second);
    std::thread::spawn(run);
    worker.flush();
    let (first, second) = (book(&first_answer), book(&second_answer));
    assert!(
        first.is_some_and(|book| book.is_final),
        "the first bar is answered, final"
    );
    assert!(
        second.is_some_and(|book| book.is_final),
        "and the second is not lost to it"
    );
}

#[test]
fn a_closing_bar_waits_until_its_facts_are_final() {
    let (worker, run) = worker(HeatmapConfig::default());
    std::thread::spawn(run);
    both_streams(&worker, 1_000, 2_000);
    let (command, answer) = ask(1_000..2_000, true);
    worker.send(command);
    worker.flush();
    assert_eq!(
        book(&answer),
        None,
        "a print within the window may still relabel a drop"
    );
    both_streams(&worker, 2_100, 2_300);
    worker.flush();
    let book = book(&answer).expect("answered once both streams passed the window");
    assert!(book.is_final);
    assert_eq!(book.state, BookState::Observed);
}

#[test]
fn a_silent_book_releases_the_bar_unfinal_once_the_tape_reaches_the_cap() {
    let (worker, run) = worker(HeatmapConfig::default());
    std::thread::spawn(run);
    both_streams(&worker, 1_000, 1_900);
    let (command, answer) = ask(1_000..2_000, true);
    worker.send(command);
    for (n, at_ms) in (2_000..2_000 + SETTLE_CAP_MS).step_by(250).enumerate() {
        worker.send(print(9_000 + n as u64, at_ms, 101, Side::Buy));
    }
    worker.flush();
    assert_eq!(
        book(&answer),
        None,
        "the tape has not run a second past the close"
    );
    worker.send(print(9_999, 2_000 + SETTLE_CAP_MS, 101, Side::Buy));
    worker.flush();
    let book = book(&answer).expect("the cap releases it");
    assert!(
        !book.is_final,
        "the book never reached the close: not final"
    );
}

#[test]
fn a_rebuild_is_answered_as_it_is_applied() {
    let (worker, run) = worker(HeatmapConfig::default());
    std::thread::spawn(run);
    both_streams(&worker, 1_000, 1_900);
    let (command, answer) = ask(1_000..2_000, false);
    worker.send(command);
    worker.flush();
    assert!(book(&answer).is_some_and(|book| !book.is_final));
}

/// A sell print at bid 100 at 1,500, beside the bid's fall from 3 to 1.
fn hit_bid(worker: &BookWorker) {
    worker.send(print(1, 1_500, 100, Side::Sell));
    worker.send(update(1_500, vec![level(100, 1)], vec![]));
    both_streams(worker, 2_000, 2_600);
}

#[test]
fn a_script_demand_labels_drops_from_real_prints_with_every_layer_off() {
    let (worker, run) = worker(dark(true));
    std::thread::spawn(run);
    hit_bid(&worker);
    let (command, answer) = ask(1_000..2_000, true);
    worker.send(command);
    worker.flush();
    let book = book(&answer).expect("final");
    let drops = book.drops.expect("observed");
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].evidence, DropEvidence::WithTrades);
    assert!(
        book.gaps.is_empty(),
        "every print was recorded: {:?}",
        book.gaps
    );
}

#[test]
fn prints_nobody_records_read_prints_off_and_unknown() {
    let (worker, run) = worker(dark(false));
    std::thread::spawn(run);
    hit_bid(&worker);
    let (command, answer) = ask(1_000..2_000, false);
    worker.send(command);
    worker.flush();
    let book = book(&answer).expect("answered at once");
    let drops = book.drops.expect("the book itself was recorded");
    assert_eq!(drops[0].evidence, DropEvidence::Unknown, "never depth_only");
    let gap = &book.gaps[0];
    assert_eq!(
        (gap.stream, gap.reason.as_str()),
        (GapStream::Prints, "prints_off")
    );
}

#[test]
fn stopping_print_recording_opens_a_prints_off_gap_until_a_print_is_recorded_again() {
    let (worker, run) = worker(dark(true));
    std::thread::spawn(run);
    both_streams(&worker, 1_000, 1_400);
    worker.send(BookCommand::ApplyVisualConfig(Box::new(dark(false))));
    both_streams(&worker, 1_500, 1_900);
    worker.send(BookCommand::ApplyVisualConfig(Box::new(dark(true))));
    both_streams(&worker, 2_000, 2_600);
    let (command, answer) = ask(1_000..2_600, false);
    worker.send(command);
    worker.flush();
    let gaps = book(&answer).expect("answered").gaps;
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let gap = &gaps[0];
    assert_eq!(gap.reason, "prints_off");
    assert_eq!(
        (gap.from_ms, gap.to_ms),
        (1_401, Some(2_000)),
        "past the last print kept, to the first again"
    );
}

#[test]
fn an_ask_reads_the_events_it_names_and_no_others() {
    let (worker, run) = worker(dark(true));
    std::thread::spawn(run);
    hit_bid(&worker);
    let read = |events| {
        let (command, answer) = ask(1_000..2_000, false);
        let BookCommand::BarBook(ask) = command else {
            panic!("an ask for a bar's book");
        };
        worker.send(BookCommand::BarBook(BarBookAsk { events, ..ask }));
        worker.flush();
        let book = book(&answer).expect("answered at once");
        (book.state, book.events.map(|events| events.entries.len()))
    };
    let cases = [
        (AskEvents::No, BookState::Observed, None),
        (AskEvents::Whole, BookState::Observed, Some(2)),
        (
            AskEvents::Forming { from_ms: 1_000 },
            BookState::Pending,
            Some(2),
        ),
        (
            AskEvents::Forming { from_ms: 1_501 },
            BookState::Pending,
            Some(0),
        ),
    ];
    for (events, state, listed) in cases {
        assert_eq!(read(events), (state, listed), "{events:?}");
    }
}

#[test]
fn a_worker_that_is_gone_drops_the_ask_unanswered() {
    let (worker, run) = worker(HeatmapConfig::default());
    let (command, answer) = ask(1_000..2_000, true);
    worker.send(command);
    drop(run);
    assert_eq!(answer.try_recv().err(), Some(TryRecvError::Disconnected));
    drop(worker);
}

/// How a live-like stream's closing bars were answered.
struct Measured {
    answered: usize,
    left: usize,
    /// The share answered final.
    share: f64,
    /// The waits, in market ms, sorted.
    waits: Vec<i64>,
}

/// A deterministic stream like a live venue's: prints every 40-160 ms,
/// arriving up to 150 ms late, and book updates every 20-100 ms, arriving up
/// to `book_lag_ms` late, each stream in its own time order; one-second bars
/// closed by the first print past them. Every closing bar asks as its closing
/// print arrives; the wait is the market time from its close to the newest
/// event the worker had when it answered.
fn measure(book_lag_ms: u64) -> Measured {
    let mut seed = 7_u64;
    let mut next = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) % below) as i64
    };
    let end_ms = 200_000;
    let mut events: Vec<(i64, i64, BookCommand)> = Vec::new();
    let (mut at_ms, mut arrive) = (1_000, 0);
    let mut prints = Vec::new();
    while at_ms < end_ms {
        arrive = (at_ms + next(150)).max(arrive);
        prints.push((arrive, at_ms));
        at_ms += 40 + next(120);
    }
    let (mut at_ms, mut arrive, mut id) = (1_000, 0, 11);
    while at_ms < end_ms {
        arrive = (at_ms + next(book_lag_ms)).max(arrive);
        let size = 1 + next(9);
        events.push((
            arrive,
            at_ms,
            depth(id, at_ms, vec![level(100, size)], vec![]),
        ));
        (at_ms, id) = (at_ms + 20 + next(80), id + 1);
    }
    for (n, (arrive, at_ms)) in prints.iter().enumerate() {
        let side = if n % 2 == 0 { Side::Buy } else { Side::Sell };
        events.push((*arrive, *at_ms, print(n as u64, *at_ms, 100, side)));
    }
    events.sort_by_key(|(arrive, at_ms, _)| (*arrive, *at_ms));

    let (worker, run) = worker(dark(true));
    std::thread::spawn(run);
    let (mut bar_open, mut bar_last) = (None::<i64>, 0);
    let mut waiting: Vec<(i64, Receiver<Vec<BarBookAnswer>>)> = Vec::new();
    let (mut newest, mut finals, mut answered) = (0, 0, 0);
    let mut waits = Vec::new();
    for (_, at_ms, command) in events {
        let closes = matches!(command, BookCommand::Trade(_))
            .then_some(at_ms)
            .filter(|at| bar_open.is_some_and(|open| at / 1_000 > open / 1_000));
        let is_print = matches!(command, BookCommand::Trade(_));
        worker.send(command);
        newest = newest.max(at_ms);
        if let Some(open) = bar_open.filter(|_| closes.is_some()) {
            let (command, answer) = ask(open..bar_last + 1, true);
            worker.send(command);
            waiting.push((bar_last + 1, answer));
            bar_open = None;
        }
        if is_print {
            bar_open.get_or_insert(at_ms);
            bar_last = at_ms;
        }
        worker.flush();
        waiting.retain(|(close, answer)| match book(answer) {
            Some(book) => {
                answered += 1;
                finals += usize::from(book.is_final);
                waits.push(newest - close);
                false
            }
            None => true,
        });
    }
    waits.sort_unstable();
    Measured {
        answered,
        left: waiting.len(),
        share: finals as f64 / answered as f64,
        waits,
    }
}

#[test]
fn live_like_answers_are_mostly_final_within_the_cap() {
    for (book_lag_ms, least_share) in [(300, 0.95), (1_500, 0.0)] {
        let measured = measure(book_lag_ms);
        let waits = &measured.waits;
        let (median, p90, most) = (
            waits[waits.len() / 2],
            waits[waits.len() * 9 / 10],
            waits[waits.len() - 1],
        );
        eprintln!(
            "bar book, book up to {book_lag_ms} ms late: {} bars, {:.1}% final, wait median {median} ms, p90 {p90} ms, most {most} ms",
            measured.answered,
            measured.share * 100.0
        );
        assert!(
            measured.answered >= 190 && measured.left <= 1,
            "every closed bar is answered"
        );
        assert!(
            most <= SETTLE_CAP_MS + 160,
            "never past the cap by more than a print's step"
        );
        assert!(measured.share >= least_share, "{}", measured.share);
    }
}
