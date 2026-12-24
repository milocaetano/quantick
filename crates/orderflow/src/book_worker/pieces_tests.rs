//! A window with more book than one build reads is finished by the worker
//! on its own, a piece a pass, and never published empty.

use super::*;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_engine::Bar;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use rust_decimal::Decimal;

const LEVELS: i64 = 100;
const UPDATES: i64 = 900;
const BAR_MS: i64 = 30_000;
const DEADLINE: Duration = Duration::from_secs(30);

fn levels(update: i64) -> Vec<BookLevel> {
    (0..LEVELS)
        .map(|at| {
            let size = 1 + (update * 7 + at * 13) % 50;
            BookLevel::new(Decimal::from(1_000 - at), Decimal::from(size)).unwrap()
        })
        .collect()
}

fn request() -> ProjectionRequest {
    let end_ms = 1_000 + UPDATES * 100;
    let mut bars: Vec<Bar> = (0..=(end_ms - 1_000) / BAR_MS)
        .map(|bar| Bar {
            open_time: 1_000 + bar * BAR_MS,
            close_time: end_ms.min(999 + (bar + 1) * BAR_MS),
            open: Decimal::from(1_000),
            high: Decimal::from(1_000),
            low: Decimal::from(1_000),
            close: Decimal::from(1_000),
            buy_volume: Decimal::ONE,
            sell_volume: Decimal::ONE,
            trade_count: 2,
        })
        .collect();
    let partial = bars.pop();
    let mut request = test_support::native_tape_request(
        (0, 1),
        (bars, partial),
        (end_ms, BAR_MS),
        (890.0, 1_010.0),
    );
    request.lane = false;
    request
}

#[test]
fn the_worker_reads_a_window_out_alone_and_never_publishes_it_empty() {
    let worker = BookWorker::start::<TestThreads>("BTCUSDT", monotonic());
    worker.send(BookCommand::SetEnabled {
        enabled: true,
        generation_floor: 1,
    });
    let mut config = test_support::native_tape_config(false, 60_000);
    config.show_depth = true;
    worker.send(BookCommand::ApplyVisualConfig(Box::new(config)));
    let depth = |event| BookCommand::Depth {
        event,
        received_at_ms: 0,
    };
    let symbol = || "BTCUSDT".to_owned();
    worker.send(depth(DepthEvent::Snapshot {
        symbol: symbol(),
        generation: 1,
        observed_at_ms: 1_000,
        effective_at_ms: 1_000,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(1, levels(0), Vec::new(), BookCoverage::Full),
    }));
    for update in 1..=UPDATES {
        let id = u64::try_from(update).unwrap() + 1;
        worker.send(depth(DepthEvent::Update {
            symbol: symbol(),
            generation: 1,
            event_time_ms: 1_000 + update * 100,
            delta: BookDelta::new(id, id, levels(update), Vec::new()),
        }));
    }
    worker.flush();

    // Asked once, with nothing sent after it.
    worker.send(BookCommand::Project(Box::new(request().into())));
    let started = std::time::Instant::now();
    let mut drawn: Vec<usize> = Vec::new();
    while drawn.len() < 2 || started.elapsed() < Duration::from_secs(2) {
        if let Some(frame) = worker.published().frame {
            let cells = frame.projection.heat_cells().count();
            assert!(cells > 0, "an empty picture was published");
            if drawn.last() != Some(&cells) {
                drawn.push(cells);
            }
        }
        assert!(started.elapsed() < DEADLINE, "pictures of {drawn:?} bands");
        std::thread::sleep(Duration::from_millis(1));
    }
    worker.flush();
    let whole = (worker.published().frame).map(|frame| frame.projection.heat_cells().count());
    assert_eq!(drawn.last().copied(), whole, "the last picture is whole");
}
