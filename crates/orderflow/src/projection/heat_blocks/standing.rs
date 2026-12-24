//! The bars that opened after the newest book update.
//!
//! A bar opens on a print, often ahead of the next book update, so no run
//! reaches it yet. A book stands until it changes: such a bar shows the last
//! known one, in the rows and colours it keeps if the next update changes
//! nothing. Never past a gap, a disconnect or a resync, which leave no book.

use super::{DraftCell, HeatAsk, PriceRows, run_draft};
use crate::grouping::{GroupingWindow, sweep_grouped_runs};
use crate::timeline::SlotSpan;

/// The last known book on each of `slots` no book update reached, one band a
/// row.
pub(super) fn standing_bands(
    ask: &HeatAsk<'_>,
    slots: &[SlotSpan],
    rows: &mut PriceRows,
) -> Vec<DraftCell> {
    let Some(book_ms) = (ask.history.latest_book_ms()).filter(|_| ask.history.is_synchronized())
    else {
        return Vec::new();
    };
    let bare = &slots[slots.partition_point(|slot| slot.start_ms < book_ms)..];
    if bare.is_empty() {
        return Vec::new();
    }
    let end_ms = book_ms.saturating_add(1);
    let standing = sweep_grouped_runs(
        ask.history.open_runs(),
        ask.coverage.iter(),
        ask.grouping,
        GroupingWindow {
            start_ms: book_ms,
            end_ms,
            open_run_end_ms: end_ms,
            price_low: ask.prices.low,
            price_high: ask.prices.high,
        },
    );
    let mut bands = Vec::with_capacity(standing.runs.len() * bare.len());
    for run in &standing.runs {
        let Some(y) = rows.get(run.price_bucket) else {
            continue;
        };
        let placed = |slot: &SlotSpan| run_draft(run, ask.timeline.slot_bounds(slot.index), y);
        bands.extend(bare.iter().map(placed));
    }
    bands
}
