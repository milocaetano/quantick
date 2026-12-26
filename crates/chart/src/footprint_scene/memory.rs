//! The footprint layer's per-pane memory and the widths it budgets: the sticky
//! detail level, the cached adaptive floor and heat cuts, and the candle width
//! each style needs to write what it writes.

use crate::footprint_lod::{AXIS_CLEARANCE_PX, LevelMemory, detailed_entry_width};
use crate::footprint_projection::heat::HeatScale;
use crate::footprint_style::{CANDLE_LANE_PX, FootprintConfig, FootprintStyle};
use rust_decimal::Decimal;

/// Clearance between a number and the bar's central axis, per side. The ladder
/// anchors text at `xc ± this`, so the floors must budget it too: draw call and
/// floor read the same constant.
pub const CENTER_GUTTER_PX: f32 = AXIS_CLEARANCE_PX;

/// The candle width, in pixels, at which a style's deepest level fits what it
/// writes: a *text* term (quantities written) plus a *furniture* term (lane, box
/// padding, gutters), without which columns overlap at the declared floor.
///
/// Moved by the trader's `detailed_from_px` ([`detailed_entry_width`]).
pub fn detailed_min_width(style: FootprintStyle, config: &FootprintConfig) -> f32 {
    let typographic = detailed_min_width_for(
        style,
        style.detailed_quantity_columns(config.cluster_show_total),
    );
    detailed_entry_width(typographic, config.detailed_from_px, config.detail_scale)
}

/// [`detailed_min_width`] for an explicit number of quantity columns.
pub fn detailed_min_width_for(style: FootprintStyle, columns: f32) -> f32 {
    let furniture = if style == FootprintStyle::Cluster {
        (columns - 1.0) * CLUSTER_GUTTER_PX
            + 2.0 * CLUSTER_BOX_PAD_PX
            + style.candle_treatment().content_inset()
    } else {
        columns * CENTER_GUTTER_PX
    };
    crate::footprint_lod::detailed_width(columns, furniture)
}

/// The detail level and row multiple with hysteresis applied, per pane.
#[derive(Debug, Default)]
pub struct FootprintLod {
    pub levels: LevelMemory,
    /// The adaptive imbalance floor and the state it was computed from:
    /// `(closed bar count, capture group)`. See [`Self::adaptive_floor`].
    floor: Option<(usize, Decimal, Decimal)>,
    /// The heat ramp's cuts and the state they were computed from:
    /// `(first slot, last slot, closed bar count, display multiple)`. See
    /// [`Self::heat_scale`].
    heat: Option<(usize, usize, usize, i64, Option<HeatScale>)>,
    /// The style the last painted frame actually drew, after any handover.
    ///
    /// Published because the candle is laid out before the layer paints, and a boxed
    /// style moves it into a lane while a style that handed over does not. One frame
    /// behind: a zoom across a style's floor lays the candle out for the old style
    /// for exactly one frame.
    pub drawn_style: Option<FootprintStyle>,
    /// What the layer said of the last frame it drew; the pane clears it before each.
    pub words: Option<crate::footprint_legend::FootprintWords>,
    /// Candles per aggression-summary mark, held through a steady zoom.
    pub candle_groups: quantick_orderflow::projection::CandleGroupMemory,
}

impl FootprintLod {
    /// The adaptive imbalance floor, recomputed only when the closed-bar count or the
    /// capture grid changes (it is a fact about closed bars, not the frame).
    pub fn adaptive_floor(
        &mut self,
        bars: usize,
        group: Decimal,
        compute: impl FnOnce() -> Decimal,
    ) -> Decimal {
        if let Some((cached_bars, cached_group, floor)) = self.floor
            && cached_bars == bars
            && cached_group == group
        {
            return floor;
        }
        let floor = compute();
        self.floor = Some((bars, group, floor));
        floor
    }

    /// The style the previous painted frame drew, or `requested` before there has
    /// been one. See [`Self::drawn_style`].
    #[must_use]
    pub fn effective_style(&self, requested: FootprintStyle) -> FootprintStyle {
        match self.drawn_style {
            // `auto` is a question: the last frame's concrete answer is the layout.
            Some(drawn) if requested == FootprintStyle::Auto => drawn,
            // A handover only goes one way: a remembered style counts only as this one's
            // fallback.
            Some(drawn) if requested.fallback() == Some(drawn) => drawn,
            _ => requested,
        }
    }

    /// The heat ramp's cuts, recomputed only when the window they describe moves.
    ///
    /// The key includes the display multiple `k`: the cuts are measured on display
    /// rows, which regroup with the **price** zoom even when the visible slots and
    /// bar count stay put.
    pub fn heat_scale(
        &mut self,
        visible: (usize, usize),
        bars: usize,
        k: i64,
        compute: impl FnOnce() -> Option<HeatScale>,
    ) -> Option<HeatScale> {
        if let Some((first, last, cached_bars, cached_k, scale)) = self.heat
            && first == visible.0
            && last == visible.1
            && cached_bars == bars
            && cached_k == k
        {
            return scale;
        }
        let scale = compute();
        self.heat = Some((visible.0, visible.1, bars, k, scale));
        scale
    }
}

/// Inset of the cluster's columns from its box, and the gutter between them.
pub const CLUSTER_BOX_PAD_PX: f32 = 2.0;

pub const CLUSTER_GUTTER_PX: f32 = 3.0;

/// How wide one cluster column is, given the body width it shares.
pub fn cluster_column_px_from(body_width: f32, columns: f32) -> f32 {
    let inner = body_width
        - CANDLE_LANE_PX
        - 2.0 * CLUSTER_BOX_PAD_PX
        - (columns - 1.0) * CLUSTER_GUTTER_PX;
    (inner / columns).max(1.0)
}
