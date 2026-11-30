//! The candle footprint layer's own state on a chart pane: whether it is on, how
//! it is configured here, its LOD memory, and the forming bar's ladder as last
//! snapshotted.

/// The footprint layer as this pane has it.
#[derive(Default)]
pub struct PaneFootprint {
    /// Whether the layer is on. A fresh launch's value comes from
    /// `config/chart-layers.toml`, not this initialiser.
    pub visible: bool,
    /// This chart's own footprint setup. The default follows the window's last
    /// setup; once configured on its own, a chart keeps its own (a split layout
    /// reads one market two ways). A tab's workspace pins only the style.
    pub config: crate::chart_footprint::ChartFootprint,
    /// The footprint's sticky detail level (hysteresis on zoom-out).
    pub lod: super::FootprintLod,
    /// The forming bar's ladder as last snapshotted, with its frame time and slot.
    /// Refreshed at ~10 Hz, but *immediately* when the slot changes, so a closed
    /// bar's ladder never lingers on the new bar.
    pub live: Option<(f64, usize, quantick_engine::BarFootprint)>,
    /// Bumped whenever [`Self::live`] is re-taken or cleared: the range-profile
    /// drawings' cache key, so they re-fold at the snapshot cadence, never per paint.
    pub live_version: u64,
}

impl PaneFootprint {
    /// The bars with a ladder: `closed` from `first_state_slot`, and the
    /// forming bar's snapshot at `partial_slot` while it is on screen.
    #[must_use]
    pub fn ladder_slots<'a>(
        &'a self,
        first_state_slot: usize,
        closed: &'a [quantick_engine::BarFootprint],
        partial_slot: Option<usize>,
    ) -> super::LadderSlots<'a> {
        let live = self.live.as_ref().map(|(_, _, ladder)| ladder);
        super::LadderSlots::new(first_state_slot, closed, partial_slot.zip(live))
    }
}
