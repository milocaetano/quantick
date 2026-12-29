//! Configured footprint presentation: layout policy and per-pane cache state.
mod pane;
pub use pane::{CandleDress, PaneFootprint};

use crate::footprint_config::CandleTreatment;
#[cfg(test)]
use crate::footprint_config::FootprintStyle;
pub use quantick_chart::footprint_lod::candle_body_fade;
#[cfg(test)]
use quantick_chart::footprint_lod::*;
#[cfg(test)]
use quantick_chart::footprint_projection::heat::HeatScale;
#[cfg(test)]
use quantick_chart::footprint_scene::memory::detailed_min_width_for;
pub use quantick_chart::footprint_scene::memory::{
    CENTER_GUTTER_PX, CLUSTER_BOX_PAD_PX, CLUSTER_GUTTER_PX, FootprintLod, cluster_column_px_from,
    detailed_min_width,
};
use quantick_chart::style::CandleStyle;
use quantick_engine::BarFootprint;
#[cfg(test)]
use rust_decimal::Decimal;

/// Quantities the sell|buy ladder writes across a row. Fixed, unlike the
/// cluster's, which the trader can switch between two and three.
#[cfg(test)]
const LADDER_QUANTITY_COLUMNS: f32 = 2.0;

/// The ladder's own Detailed floor. Kept as a named value because the
/// level tests reason about a single reference width; every *style* asks
/// [`detailed_min_width`] for its own.
#[cfg(test)]
fn ladder_detailed_min_width() -> f32 {
    detailed_min_width_for(FootprintStyle::Ladder, LADDER_QUANTITY_COLUMNS)
}

/// The row floors moved into config (`profile_row_px`, `number_row_px`,
/// same defaults); the constant stays as the tests' reference value.
#[cfg(test)]
const DEFAULT_FLOORS: RowFloors = RowFloors::new(4.0, DETAILED_MIN_ROW);

/// What a *painting* footprint layer does to the candles under it: the lane it
/// takes at the left of each slot, and the candle style it leaves (`None`: the
/// chart's own).
///
/// `paints` is whether the layer *draws* this frame, not whether ladders are
/// accumulating (a fixed-range profile folds them with the layer hidden). The
/// layer that does not paint does not dress.
#[must_use]
pub fn candle_dressing(
    paints: bool,
    treatment: CandleTreatment,
    candle_width: f32,
    fade_end: f32,
    base: CandleStyle,
) -> (f32, Option<CandleStyle>) {
    if !paints {
        return (0.0, None);
    }
    match treatment {
        // The body fill fades out and the outline steps in as the zoom crosses into detail.
        CandleTreatment::Fade => {
            let body = candle_body_fade(candle_width, fade_end);
            let dressed = (body < 1.0).then(|| {
                let mut faded = base;
                faded.fill_opacity *= body;
                faded.outline_opacity = faded.outline_opacity.max(1.0 - body);
                faded
            });
            (treatment.content_inset(), dressed)
        }
        // Beside the box the candle is solid again: nothing is behind it, and an
        // outline-only sliver reads as a scratch.
        CandleTreatment::Sidebar => {
            let mut sidebar = base;
            sidebar.fill_opacity = 1.0;
            (treatment.content_inset(), Some(sidebar))
        }
    }
}

/// The bar slots a footprint has a ladder to draw in: the only candles it may
/// dress. A bar with no ladder (history prefix with no tape, or nothing traded)
/// has nothing to read inside its body, so it is not faded.
#[derive(Debug, Clone, Copy)]
pub struct LadderSlots<'a> {
    first_state_slot: usize,
    closed: &'a [BarFootprint],
    partial_slot: Option<usize>,
}

impl<'a> LadderSlots<'a> {
    /// Closed ladders indexed from `first_state_slot` (the prefix length),
    /// and the forming bar's ladder at its slot, when it is on screen.
    #[must_use]
    pub fn new(
        first_state_slot: usize,
        closed: &'a [BarFootprint],
        partial: Option<(usize, &BarFootprint)>,
    ) -> Self {
        Self {
            first_state_slot,
            closed,
            partial_slot: partial
                .filter(|(_, ladder)| !ladder.levels().is_empty())
                .map(|(slot, _)| slot),
        }
    }

    #[must_use]
    pub fn carries(&self, slot: usize) -> bool {
        self.partial_slot == Some(slot)
            || slot
                .checked_sub(self.first_state_slot)
                .and_then(|index| self.closed.get(index))
                .is_some_and(|ladder| !ladder.levels().is_empty())
    }
}

/// The styles one frame's candles paint in: the chart's own, and the footprint's
/// for the bars it has a ladder for.
#[derive(Debug, Clone, Copy)]
pub struct CandleStyles<'a> {
    base: &'a CandleStyle,
    dressed: Option<(&'a CandleStyle, LadderSlots<'a>)>,
}

impl<'a> CandleStyles<'a> {
    /// `dressed` is the footprint's style this frame, if it dresses at all.
    #[must_use]
    pub fn new(
        base: &'a CandleStyle,
        dressed: Option<&'a CandleStyle>,
        ladders: LadderSlots<'a>,
    ) -> Self {
        Self {
            base,
            dressed: dressed.map(|style| (style, ladders)),
        }
    }

    /// The style the frame's candle layout follows: the dressed one while the
    /// footprint dresses, so every bar keeps one width.
    #[must_use]
    pub fn frame(&self) -> &'a CandleStyle {
        self.dressed.map_or(self.base, |(style, _)| style)
    }

    #[must_use]
    pub fn of(&self, slot: usize) -> &'a CandleStyle {
        if self.dresses(slot) {
            self.frame()
        } else {
            self.base
        }
    }

    /// Whether the footprint dresses the bar at `slot`: it has a ladder there.
    #[must_use]
    pub fn dresses(&self, slot: usize) -> bool {
        self.dressed
            .is_some_and(|(_, ladders)| ladders.carries(slot))
    }

    /// The candle lane, `lane` px, that the bar at `slot` moves into: only a dressed
    /// bar's.
    #[must_use]
    pub fn lane(&self, slot: usize, lane: f32) -> f32 {
        if self.dresses(slot) { lane } else { 0.0 }
    }
}

/// The same, from a candle width rather than a body width — what the floor's
/// own test asks.
#[cfg(test)]
fn cluster_column_px(candle_width: f32) -> f32 {
    cluster_column_px_from(
        candle_width * TYPICAL_BODY_FRAC,
        FootprintStyle::Cluster.detailed_quantity_columns(
            crate::footprint_config::FootprintConfig::default().cluster_show_total,
        ),
    )
}

#[cfg(test)]
#[path = "footprint_presentation_tests.rs"]
mod footprint_presentation_tests;
