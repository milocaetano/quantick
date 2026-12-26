use super::*;
use crate::history_publication::HistoryPublication;
use quantick_backpressure::worker::{barrier::WORKER_REPLY_WAIT, test_threads::TestThreads};
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;
use std::time::{Duration, Instant};

fn trade(id: u64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: id as i64 * 1000,
        price: Decimal::from(100 + id % 5),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

#[test]
fn a_recut_on_the_host_thread_publishes_the_older_pages_under_the_display() {
    let mut displayed = ChartState::new(TICK.of(3));
    displayed.ingest_backfill(&(20..30).map(trade).collect::<Vec<_>>());
    let mut publication = HistoryPublication::<RecutThread<TestThreads>>::default();
    publication.enqueue(Arc::new((1..20).map(trade).collect()));
    let deadline = Instant::now() + WORKER_REPLY_WAIT;
    while !publication.poll(&displayed) {
        assert!(Instant::now() < deadline, "the recut thread never answered");
        std::thread::sleep(Duration::from_millis(1));
    }
    let published = publication.take_ready(&displayed).expect("a ready recut");
    assert_eq!(published.trades().len(), 29);
    publication.retire(displayed);
}
