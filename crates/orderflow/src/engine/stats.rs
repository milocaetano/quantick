//! What the last projection cost and dropped, read back by `readout` into the published health.

use rust_decimal::Decimal;

use crate::config::HeatmapConfig;

pub(super) struct ProjectionStats {
    pub(super) cells: usize,
    pub(super) aggressions: usize,
    pub(super) liquidity_events: usize,
    pub(super) dropped_cells: usize,
    pub(super) folded_aggressions: usize,
    pub(super) floored_quantity: Decimal,
    pub(super) dropped_liquidity_events: usize,
    pub(super) effective_grouping: Decimal,
    pub(super) effective_grouping_multiple: u32,
    pub(super) projection_ms: f32,
    /// Cost of the half rebuilt on every request, which is the one that has to
    /// stay inside a frame's budget.
    pub(super) live_ms: f32,
}

impl ProjectionStats {
    /// All zero, grouping at `price_grouping` with multiple 1.
    pub(super) fn new(price_grouping: Decimal) -> Self {
        Self {
            cells: 0,
            aggressions: 0,
            liquidity_events: 0,
            dropped_cells: 0,
            folded_aggressions: 0,
            floored_quantity: Decimal::ZERO,
            dropped_liquidity_events: 0,
            effective_grouping: price_grouping,
            effective_grouping_multiple: 1,
            projection_ms: 0.0,
            live_ms: 0.0,
        }
    }
}

impl Default for ProjectionStats {
    fn default() -> Self {
        Self::new(HeatmapConfig::default().price_grouping)
    }
}
