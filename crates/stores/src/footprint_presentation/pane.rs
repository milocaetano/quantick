//! The candle footprint layer's own state on a chart pane: whether it is on, how
//! it is configured here, its LOD memory, and the forming bar's ladder as last
//! snapshotted.

/// How often the forming bar's footprint ladder is re-snapshotted for
/// drawing, in seconds. ~10 Hz: the eye reads the pattern, not the ticking
/// digits, and a layout that repaints per print reflows under the pointer.
const LIVE_LADDER_REFRESH_S: f64 = 0.1;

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
    /// Snapshot the forming bar's ladder at ~10 Hz rather than per print;
    /// between snapshots the drawn numbers hold still. Taken with the
    /// accumulation switch, because it has two consumers — the footprint layer
    /// and the range-profile drawings — and each reading the live ladder on its
    /// own cadence would show two different bars.
    pub fn snapshot_live_ladder(
        &mut self,
        partial_ladder: Option<&quantick_engine::BarFootprint>,
        closed_total: usize,
        now: f64,
    ) {
        match partial_ladder {
            Some(partial_ladder) => {
                let stale = self.live.as_ref().is_none_or(|(taken, snapshot_slot, _)| {
                    *snapshot_slot != closed_total || now - *taken >= LIVE_LADDER_REFRESH_S
                });
                if stale {
                    self.live = Some((now, closed_total, partial_ladder.clone()));
                    self.live_version = self.live_version.wrapping_add(1);
                }
            }
            None => {
                if self.live.take().is_some() {
                    self.live_version = self.live_version.wrapping_add(1);
                }
            }
        }
    }

    /// The forming bar's snapshotted ladder, as both of its consumers read it.
    #[must_use]
    pub fn live_ladder(&self) -> Option<&quantick_engine::BarFootprint> {
        self.live.as_ref().map(|(_, _, ladder)| ladder)
    }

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
