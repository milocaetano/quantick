//! A held tape folded in pieces is finished by the worker on its own: it
//! comes back within a frame though nothing else arrives, and a flush is
//! answered only once the held tape is whole.

use super::test_support::{native_tape_config, native_tape_request};
use super::*;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_engine::{Bar, Side};
use std::time::Duration;

const WINDOW_MS: i64 = 600_000;
/// Twenty minutes of one print a second: a 600 s hold spans two blocks, many
/// pieces of market time.
const PRINTS: i64 = 1_200;
const BAR_MS: i64 = 60_000;
/// How long the worker may take to finish the fold on its own.
const DEADLINE: Duration = Duration::from_secs(20);

fn trades() -> Vec<Trade> {
    (0..PRINTS)
        .map(|second| Trade {
            agg_id: u64::try_from(second).unwrap(),
            timestamp_ms: 1_000 + second * 1_000,
            price: Decimal::from(100 + second % 3),
            quantity: Decimal::ONE,
            side: if second % 2 == 0 {
                Side::Buy
            } else {
                Side::Sell
            },
        })
        .collect()
}

fn request(trades: &[Trade]) -> ProjectionRequest {
    let mut bars: Vec<Bar> = Vec::new();
    for trade in trades {
        match bars.last_mut() {
            Some(bar) if trade.timestamp_ms - bar.open_time < BAR_MS => bar.extend(trade),
            _ => bars.push(Bar::opened_by(trade)),
        }
    }
    let partial = bars.pop();
    let latest_ms = trades.last().map_or(0, |trade| trade.timestamp_ms);
    native_tape_request((0, 1), (bars, partial), (latest_ms, BAR_MS), (95.0, 105.0))
}

#[test]
fn the_worker_finishes_a_held_fold_alone_and_a_flush_waits_for_it() {
    let worker = BookWorker::start::<TestThreads>("WINZ26", monotonic());
    let trades = trades();
    let latest_ms = trades.last().map_or(0, |trade| trade.timestamp_ms);
    worker.send(BookCommand::SetEnabled {
        enabled: true,
        generation_floor: 1,
    });
    worker.send(BookCommand::ApplyVisualConfig(Box::new(
        native_tape_config(false, WINDOW_MS),
    )));
    worker.send(BookCommand::HistoryTrades(trades.clone()));
    worker.send(BookCommand::Project(Box::new(request(&trades).into())));
    worker.flush();

    // Held with nothing sent after it: the worker comes back for the rest.
    let end_ms = latest_ms - 5_000;
    worker.send(BookCommand::TapeEnd(Some(end_ms)));
    let started = std::time::Instant::now();
    let held = loop {
        let published = worker.published();
        if let Some(past) = published.past_tape
            && published.rebuilds.held_fold_pending_pieces == 0
        {
            break (past, published.rebuilds);
        }
        assert!(
            started.elapsed() < DEADLINE,
            "the worker never finished the held fold on its own"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(held.0.end_ms, end_ms);
    assert_eq!(held.1.held_fold_pending_pieces, 0);
    assert!(
        held.1.held_tape_continued > 0,
        "the hold was folded in more than one pass"
    );

    // A jump to other blocks, then a flush: answered with the whole tape.
    let far_ms = latest_ms - 2 * WINDOW_MS + 30_000;
    worker.send(BookCommand::TapeEnd(Some(far_ms)));
    worker.flush();
    let published = worker.published();
    assert_eq!(
        published.past_tape.map(|past| past.end_ms),
        Some(far_ms),
        "a flush is answered with the whole held tape"
    );
    assert_eq!(published.rebuilds.held_fold_pending_pieces, 0);
}
