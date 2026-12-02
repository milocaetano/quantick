//! App-local event constructors for existing tests.
use super::{IndicatorEvent, SlotId};
use quantick_indicators::IndicatorDescriptor;

/// A `Rebuilt` carrying only the shape a test cares about: no paint, no
/// bound inputs, not stale, and the row count taken from the columns.
///
/// The row count is a field rather than a derivation in production
/// precisely because a paint-only indicator has no column to count — but
/// every test here declares plots, so deriving it is exact for them and
/// keeps the fixtures readable.
pub(crate) fn rebuilt(
    slot: SlotId,
    descriptor: IndicatorDescriptor,
    columns: Vec<Vec<f64>>,
) -> IndicatorEvent {
    IndicatorEvent::Rebuilt {
        slot,
        descriptor,
        rows: columns.first().map_or(0, Vec::len),
        columns,
        bar_paint: Vec::new(),
        inputs: Vec::new(),
        stale: None,
    }
}

/// A print on a deterministic ±2 wiggle, one every 100 ms from 1 s.
pub(crate) fn trade(i: u64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id: i,
        timestamp_ms: 1_000 + i as i64 * 100,
        price: rust_decimal::Decimal::from(100 + (i % 5) as i64 - 2),
        quantity: rust_decimal::Decimal::ONE,
        side: if i.is_multiple_of(2) {
            quantick_engine::Side::Buy
        } else {
            quantick_engine::Side::Sell
        },
    }
}
