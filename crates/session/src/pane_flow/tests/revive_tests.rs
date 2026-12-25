//! A book worker that panics is started again once, and then says so.
use super::super::*;
use super::pane_on;
use quantick_backpressure::progress::{Phase, WorkerProgress, test_support::Gate};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::connection_state::Book;
use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};
use quantick_orderflow::engine::CaptureStatus;
use quantick_sources::link_request::{BookCommand as LinkBook, LinkRequest};

use crate::tab::test_support::{tab, test_config};

const SYMBOL: &str = "WINZ26";

/// A book worker that panicked on its first command.
fn fallen() -> BookWorker {
    let gate = Gate::new();
    let (applying, fallen) = (gate.hold(Phase::Applying), gate.hold(Phase::Unwound));
    let (worker, run) = BookWorker::prepared_for_test(SYMBOL, WorkerProgress::with_clock(gate));
    worker.send(BookCommand::ResetSummaryCounters);
    std::thread::spawn(run);
    applying.reached();
    applying.unwind();
    fallen.reached();
    fallen.release();
    worker
}

/// Panic the pane's book worker, its last publication on the rows it had.
fn fall(view: &mut OrderflowPane<TestThreads>) {
    let mut worker = fallen().opening_on(view.worker.published_base_grouping());
    worker.expect_fall();
    view.worker = worker;
}

fn snapshot(generation: u64, at_ms: i64) -> DepthEvent {
    snapshot_of(SYMBOL, generation, at_ms)
}

fn snapshot_of(symbol: &str, generation: u64, at_ms: i64) -> DepthEvent {
    let level = |price: i64| BookLevel::new(Decimal::from(price), Decimal::from(5)).unwrap();
    DepthEvent::Snapshot {
        symbol: symbol.into(),
        generation,
        observed_at_ms: at_ms,
        effective_at_ms: at_ms,
        price_step: Some(Decimal::from(5)),
        snapshot: BookSnapshot::new(
            1,
            vec![level(100)],
            vec![level(105)],
            BookCoverage::Limited { levels_per_side: 1 },
        ),
    }
}

/// The new worker keeps the pane's look and price grid, and waits for the
/// tab to ask the feed for a snapshot; the book it then gets is live.
#[test]
fn a_fallen_book_worker_starts_again_and_records_the_next_book() {
    let mut view = pane_on(SYMBOL);
    view.set_enabled(true, 1);
    view.observe_tape_price_grid(Decimal::from(5), Some(Decimal::from(100)));
    view.worker.flush();
    view.sync_published();
    let (look, rows) = (view.config.clone(), view.published.base_price_grouping);
    fall(&mut view);

    // A hidden tab only hands depth over: that alone brings the worker back.
    view.handle_depth_event_at(snapshot(1, 1_000), 1_000);
    assert!(!view.worker.fell());
    assert!(!view.enabled(), "the tab asks for a new snapshot");
    // Before the new thread has published: a refold on other rows is slow.
    assert_eq!(view.capture_grouping_now(), rows);
    view.sync_published();
    assert_eq!(view.published.base_price_grouping, rows);
    assert_eq!(view.config.price_grouping, rows);

    view.set_enabled(true, 2);
    view.handle_depth_event_at(snapshot(2, 2_000), 2_000);
    view.worker.flush();
    view.sync_published();
    let health = &view.published.health;
    assert_eq!((health.generation, health.bid_levels), (Some(2), 1));
    assert_eq!(view.published.base_price_grouping, rows);
    assert_eq!(view.config, look);
}

/// The whole way round: the tab's next heartbeat asks the feed for the book
/// again, and the snapshot that answers is live.
#[test]
fn the_tab_asks_its_feed_for_the_book_a_fallen_worker_lost() {
    let config = test_config();
    let mut tab = tab();
    tab.ensure_book_capture(&config);
    tab.port.requests.clear();

    fall(tab.tape_mut());
    tab.tape_mut().sync_published();
    tab.ensure_book_capture(&config);
    let [LinkRequest::Book(LinkBook::Restart { initial_generation })] = tab.port.requests[..]
    else {
        panic!("one restart of the book: {:?}", tab.port.requests);
    };
    tab.ensure_book_capture(&config);
    assert_eq!(tab.port.requests.len(), 1, "asked once");

    let symbol = tab.core.symbol.clone();
    let tape = tab.tape_mut();
    tape.handle_depth_event_at(snapshot_of(&symbol, initial_generation, 2_000), 2_000);
    tape.worker.flush();
    tape.sync_published();
    assert_eq!(tape.published.health.bid_levels, 1);
}

/// Prints alone bring it back too: a feed may have no book.
#[test]
fn a_print_starts_a_fallen_worker_again() {
    let print = Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    let mut view = pane_on(SYMBOL);
    fall(&mut view);
    view.record_trade(&print);
    assert!(!view.worker.fell());
    let mut view = pane_on(SYMBOL);
    fall(&mut view);
    view.record_history(&[print]);
    assert!(!view.worker.fell());
}

#[test]
fn a_worker_that_falls_again_at_once_stays_down_and_says_so() {
    let mut view = pane_on(SYMBOL);
    fall(&mut view);
    view.sync_published();
    assert!(!view.worker.fell(), "the first fall is restarted");
    fall(&mut view);
    for _ in 0..3 {
        view.sync_published();
        assert!(view.worker.fell(), "no loop");
        assert!(matches!(view.published.status, CaptureStatus::WorkerDown));
        assert_eq!(
            view.connection_book(),
            Book::Lost,
            "with the map hidden too"
        );
    }

    view.reset_for_symbol("WDOF27");
    view.sync_published();
    assert!(!view.worker.fell(), "another market starts afresh");
}

/// The rows of the market left never size the next one, whoever looks first.
#[test]
fn a_market_changed_after_a_fall_sizes_its_own_rows() {
    let mut view = pane_on(SYMBOL);
    view.observe_tape_price_grid(Decimal::from(5), Some(Decimal::from(100)));
    view.worker.flush();
    view.sync_published();
    let old = view.published.base_price_grouping;
    assert_eq!(old, Decimal::from(5));
    fall(&mut view);

    view.reset_for_symbol("WDOF27");
    assert_ne!(view.capture_grouping_now(), old);
    view.observe_tape_price_grid(Decimal::ONE, Some(Decimal::from(100)));
    view.worker.flush();
    view.sync_published();
    assert_eq!(view.published.base_price_grouping, Decimal::ONE);
}

/// No other test may pass over a book worker that panicked in it.
#[test]
#[should_panic(expected = "the book worker panicked during this test")]
fn a_fall_nobody_expected_fails_its_test() {
    drop(fallen());
}
