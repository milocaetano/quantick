//! A book worker that panics is started again once, and then says so.
use super::super::*;
use super::pane_on;
use quantick_backpressure::progress::{Phase, WorkerProgress, test_support::Gate};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};
use quantick_orderflow::engine::CaptureStatus;

const SYMBOL: &str = "WINZ26";

/// Panic the pane's book worker on its next command.
fn fall(view: &mut OrderflowPane<TestThreads>) {
    let gate = Gate::new();
    let (applying, fallen) = (gate.hold(Phase::Applying), gate.hold(Phase::Unwound));
    let (mut worker, run) = BookWorker::prepared_for_test(SYMBOL, WorkerProgress::with_clock(gate));
    worker.expect_fall();
    worker.send(BookCommand::ResetSummaryCounters);
    std::thread::spawn(run);
    applying.reached();
    applying.unwind();
    fallen.reached();
    fallen.release();
    view.worker = worker;
}

fn snapshot(generation: u64, at_ms: i64) -> DepthEvent {
    let level = |price: i64| BookLevel::new(Decimal::from(price), Decimal::from(5)).unwrap();
    DepthEvent::Snapshot {
        symbol: SYMBOL.into(),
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

    view.set_enabled(true, 2);
    view.handle_depth_event_at(snapshot(2, 2_000), 2_000);
    view.worker.flush();
    view.sync_published();
    let health = &view.published.health;
    assert_eq!((health.generation, health.bid_levels), (Some(2), 1));
    assert_eq!(view.published.base_price_grouping, rows);
    assert_eq!(view.config, look);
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
    }

    view.reset_for_symbol("WDOF27");
    view.sync_published();
    assert!(!view.worker.fell(), "another market starts afresh");
}

/// No other test may pass over a book worker that panicked in it.
#[test]
#[should_panic(expected = "the book worker panicked during this test")]
fn a_fall_nobody_expected_fails_its_test() {
    let gate = Gate::new();
    let applying = gate.hold(Phase::Applying);
    let fallen = gate.hold(Phase::Unwound);
    let (worker, run) = BookWorker::prepared_for_test(SYMBOL, WorkerProgress::with_clock(gate));
    worker.send(BookCommand::ResetSummaryCounters);
    std::thread::spawn(run);
    applying.reached();
    applying.unwind();
    fallen.reached();
    fallen.release();
    drop(worker);
}
