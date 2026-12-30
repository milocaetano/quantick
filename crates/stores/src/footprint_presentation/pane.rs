//! The candle footprint layer's own state on a chart pane: whether it is on, how
//! it is configured here, its LOD memory, and the forming bar's ladder as last
//! snapshotted.

use quantick_chart::style::CandleStyle;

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

/// How the candles sit under the footprint this frame: the body's
/// half-width, the lane a sidebar candle keeps, the half-width the ladder's
/// content spans, and the faded style the layer leaves the candle in.
#[derive(Debug, Clone)]
pub struct CandleDress {
    pub half: f32,
    pub candle_lane: f32,
    pub content_half: f32,
    pub faded: Option<CandleStyle>,
}

impl CandleDress {
    /// How the candle behaves under the footprint is the *style's* answer,
    /// not the frame's: a style that draws inside the candle needs its
    /// interior, and one that draws in a box beside it needs the candle out
    /// of the way entirely. With the layer off, candles are untouched at any
    /// zoom.
    #[must_use]
    pub fn resolve(
        footprint: &PaneFootprint,
        window: &crate::footprint_config::FootprintConfig,
        base: CandleStyle,
        (paints, candle_width, text_width_scale): (bool, f32, f32),
    ) -> Self {
        let half = base.body_half_width(candle_width);
        // The style that will actually draw, not the one that was asked for:
        // a style below its own zoom floor hands over, and the candle must be
        // laid out for whichever one paints. Asking the requested style put a
        // sidebar lane under a style that draws full width.
        let config = footprint.config.resolve(window);
        let treatment = footprint
            .lod
            .effective_style(config.style)
            .candle_treatment();
        // The lane a sidebar candle keeps at the left of its slot, and the
        // style the layer leaves the candle in. Both from one function, whose
        // whole point is that they answer to `paints` and never to the
        // accumulation switch — see `candle_dressing`.
        let fade_end = config.body_fade_end_px() * text_width_scale;
        let (candle_lane, faded) =
            super::candle_dressing(paints, treatment, candle_width, fade_end, base);
        // The half-width the footprint's content actually spans. The lane is
        // cut out of *this*, so the candle placed beside it has to be measured
        // from the same edge — measuring from the candle's own body width put
        // it inside the box the lane was reserved next to, where the opaque
        // plate then painted straight over it.
        let content_half = treatment.content_half_width(candle_width, half);
        Self {
            half,
            candle_lane,
            content_half,
            faded,
        }
    }
}
