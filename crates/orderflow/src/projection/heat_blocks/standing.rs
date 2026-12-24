//! The book past its newest update.
//!
//! A bar opens on a print, often ahead of the next book update, so no run
//! reaches it yet, and none reaches the end of the bar that update fell in.
//! A book stands until it changes: both show the last known one, in the rows
//! and colours they keep if the next update changes nothing. Never past a
//! gap, a disconnect or a resync, which leave no book. Only beside a tape:
//! without one a bar draws its runs on their own clock.

use super::{DraftCell, HeatAsk, Piece, PriceRows, run_draft};
use crate::grouping::{GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::timeline::{BarTimeline, SlotSpan};

/// The levels open at a synchronized book's newest update.
pub(super) struct Standing {
    book_ms: i64,
    runs: Vec<VisualLiquidityRun>,
}

impl Standing {
    /// `None` without a synchronized book.
    pub(super) fn of(ask: &HeatAsk<'_>) -> Option<Self> {
        let book_ms = (ask.history.latest_book_ms()).filter(|_| ask.history.is_synchronized())?;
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
        Some(Self {
            book_ms,
            runs: standing.runs,
        })
    }

    /// Each level from the newest update to the end of the bar that update
    /// fell in; none when the update opened or closed a bar.
    pub(super) fn through_its_bar(&self, timeline: &BarTimeline) -> Vec<Piece> {
        let book_ms = self.book_ms;
        let Some(bar) = (timeline.slots_between(book_ms, book_ms.saturating_add(1)))
            .find(|slot| slot.start_ms < book_ms && book_ms < slot.end_ms)
        else {
            return Vec::new();
        };
        let rest = |run: &VisualLiquidityRun| Piece {
            run: VisualLiquidityRun {
                start_ms: book_ms,
                end_ms: bar.end_ms,
                ..run.clone()
            },
            continues: true,
        };
        self.runs.iter().map(rest).collect()
    }

    /// One band a row on each of `slots` no book update reached.
    pub(super) fn bands(
        &self,
        timeline: &BarTimeline,
        slots: &[SlotSpan],
        rows: &mut PriceRows,
    ) -> Vec<DraftCell> {
        let bare = &slots[slots.partition_point(|slot| slot.start_ms < self.book_ms)..];
        let mut bands = Vec::with_capacity(self.runs.len() * bare.len());
        for run in &self.runs {
            let Some(y) = rows.get(run.price_bucket) else {
                continue;
            };
            let placed = |slot: &SlotSpan| run_draft(run, timeline.slot_bounds(slot.index), y);
            bands.extend(bare.iter().map(placed));
        }
        bands
    }
}
