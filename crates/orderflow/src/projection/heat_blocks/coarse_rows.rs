//! Neighbouring price rows drawn as one, once a window beside a tape shows
//! too many bars to draw every row of each.
//!
//! Contract: how many rows merge is read off the window's bars, held price
//! span and grouping, never off the book, and the same merge serves the forming
//! bar, the bars ahead of the book and the sealed ones. So a bar's rows are
//! the same before and after it closes, and none is ever left empty: a merged
//! row shows the band with the largest level, the brightest.
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::grouping::EffectiveGrouping;
use crate::projection::constants::SUMMARY_BANDS_A_SCREEN;
use crate::projection::heat_cells::{DraftCell, bucket_rows};
use crate::projection::model::PriceWindow;

/// The rows a bar beside a tape is drawn on.
#[derive(Debug, Clone, Copy)]
pub(in crate::projection) struct CoarseRows {
    /// How many rows of the projection one drawn row covers: a power of two.
    merged: u32,
    /// The projection's grouping, its buckets as wide as the drawn rows.
    grouping: EffectiveGrouping,
    prices: PriceWindow,
}

impl CoarseRows {
    /// The rows of a window of `slots` bars over `prices`: few enough that
    /// all the bars hold about [`SUMMARY_BANDS_A_SCREEN`] bands a screen of
    /// prices. Counted on `visible_span`, the held span the grouping was
    /// resolved on, and not on `prices`, which a pan reads again; both counts
    /// are rounded up to a power of two.
    pub(in crate::projection) fn of(
        prices: PriceWindow,
        grouping: EffectiveGrouping,
        visible_span: Decimal,
        slots: usize,
    ) -> Self {
        let share = (SUMMARY_BANDS_A_SCREEN / slots.max(1).next_power_of_two()).max(1);
        let rows = (visible_span / grouping.bucket_width).ceil();
        let rows = rows.to_u32().unwrap_or(1 << 31).clamp(1, 1 << 31);
        let merged = (rows.next_power_of_two() as usize / share).max(1);
        let merged = u32::try_from(merged).unwrap_or(u32::MAX);
        Self {
            merged,
            grouping: EffectiveGrouping {
                bucket_width: grouping.bucket_width.saturating_mul(merged.into()),
                ..grouping
            },
            prices,
        }
    }

    pub(in crate::projection) fn merged(self) -> u32 {
        self.merged
    }

    /// `drafts`, on the drawn rows, one a bar and row. The one with
    /// the largest level keeps its own price and size, which a hover reads.
    pub(super) fn merge(self, drafts: Vec<DraftCell>) -> Vec<DraftCell> {
        if self.merged == 1 {
            return drafts;
        }
        let width = self.grouping.bucket_width;
        let mut largest: BTreeMap<_, DraftCell> = BTreeMap::new();
        for draft in drafts {
            let low = (draft.price_bucket / width).floor() * width;
            match largest.entry((draft.x0.to_bits(), low)) {
                Entry::Vacant(row) => {
                    if let Some((y0, y1)) = bucket_rows(low, self.grouping, self.prices) {
                        row.insert(DraftCell { y0, y1, ..draft });
                    }
                }
                Entry::Occupied(mut row) => {
                    let (y0, y1) = (row.get().y0, row.get().y1);
                    let size = |band: &DraftCell| (band.peak, band.quantity);
                    if size(&draft) > size(row.get()) {
                        row.insert(DraftCell { y0, y1, ..draft });
                    }
                }
            }
        }
        largest.into_values().collect()
    }
}

#[cfg(test)]
#[path = "coarse_rows_tests.rs"]
mod tests;
