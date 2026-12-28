use super::*;
use quantick_engine::Side;
use quantick_engine::bar_registry::definitions::{TICK, TIME, VOLUME};
use rust_decimal::Decimal;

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
fn recut_matches_the_serial_engine_with_footprints_and_a_live_tail() {
    for spec in [TICK.of(3), TIME.of(5000), VOLUME.of(Decimal::from(3))] {
        let mut displayed = ChartState::new(spec);
        displayed.set_footprint_enabled(true);
        displayed.ingest_backfill(&(10..20).map(trade).collect::<Vec<_>>());
        displayed.ingest_live(&trade(20));
        let pages = vec![
            Arc::new((5..10).map(trade).collect()),
            Arc::new((1..5).map(trade).collect()),
        ];
        let mut recut = displayed.history_rebuild(pages).run(|| false).unwrap();
        displayed.prepend_history(&(1..10).map(trade).collect::<Vec<_>>());
        recut.ingest_live(&trade(21));
        displayed.ingest_live(&trade(21));
        assert_eq!(recut.bars(), displayed.bars());
        assert_eq!(recut.partial(), displayed.partial());
        assert_eq!(recut.bar_footprints(), displayed.bar_footprints());
        assert_eq!(recut.backfill_boundary(), displayed.backfill_boundary());
        assert_eq!(
            recut.trades().iter().collect::<Vec<_>>(),
            displayed.trades().iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn cancellation_discards_a_partial_recut_without_touching_the_display() {
    let mut displayed = ChartState::new(TICK.of(3));
    displayed.ingest_backfill(&(10..20).map(trade).collect::<Vec<_>>());
    let mut polls = 0;
    assert!(
        displayed
            .history_rebuild(vec![Arc::new(vec![trade(9)])])
            .run(|| {
                polls += 1;
                polls == 4
            })
            .is_none()
    );
    assert_eq!(displayed.trades().len(), 10);
    assert_eq!(displayed.trades()[0].agg_id, 10);
}
