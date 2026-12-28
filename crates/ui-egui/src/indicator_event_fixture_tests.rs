//! App-local indicator event constructors for the window's tests.
use quantick_chart::indicator_session::{IndicatorEvent, SlotId};
use quantick_indicators::IndicatorDescriptor;

/// A `Rebuilt` carrying only the shape a test cares about: no paint, no
/// bound inputs, not stale, and the row count taken from the columns.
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
