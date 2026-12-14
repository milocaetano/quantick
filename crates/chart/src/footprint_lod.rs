//! The footprint layer's level of detail: which [`DetailLevel`] a zoom
//! supports and which display multiple of the capture grid its rows take,
//! the row side held through a two-sided dead band, the width side strict.
//!
//! The level is the *minimum* of what width and row height allow; a thin row
//! first coarsens the grouping ([`GROUP_SNAP`]) before a level is dropped.

pub mod typography;

pub use crate::constants::{
    AXIS_CLEARANCE_PX, COMPACT_FROM_PX, COMPACT_MIN_ROW, COMPACT_MIN_WIDTH, DETAILED_FROM_PX,
    DETAILED_MIN_ROW, DETAILED_MIN_WIDTH, GLYPH_EM, GROUP_SNAP, LADDER_MIN_FONT_PX,
    LEVEL_ENTRY_MARGIN, MARKS_MIN_WIDTH, PROFILE_MIN_WIDTH, QUANTITY_GLYPHS, QUANTITY_PADDING_PX,
    QUANTITY_PX, TYPICAL_BODY_FRAC,
};
use crate::constants::{LEVEL_HYSTERESIS, MAX_SPLIT_HINT_STRETCH, PROFILE_HYSTERESIS};

/// How much detail the current zoom supports. Ordered: more detail is greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DetailLevel {
    /// Below every readable threshold: the layer paints nothing and the
    /// legend says why, because an on-but-invisible layer reads as broken.
    Off,
    /// POC dot and stacked-zone marks only. Nothing here is a number.
    Marks,
    /// Textless histogram per row, POC emphasized, zone ticks on the edge.
    Profile,
    /// One abbreviated delta number per row.
    Compact,
    /// The full sell × buy ladder with imbalance highlights and the extreme
    /// ratio badges.
    Detailed,
}

/// The shortest a display row may draw at each level, in pixels: the price
/// rows merge (a coarser display multiple) until they reach it.
/// Always passed whole, so no caller falls back to a default floor silently.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowFloors {
    pub profile: f32,
    pub compact: f32,
    pub detailed: f32,
}

impl RowFloors {
    /// The floors from the two settings: `profile_row_px` for the bands and
    /// `number_row_px` for Detailed, Compact keeping its one-pixel lead.
    #[must_use]
    pub const fn new(profile_row_px: f32, number_row_px: f32) -> Self {
        Self {
            profile: profile_row_px,
            compact: number_row_px - (DETAILED_MIN_ROW - COMPACT_MIN_ROW),
            detailed: number_row_px,
        }
    }

    /// The floor a level's rows are held to; Marks and Off take Profile's.
    #[must_use]
    pub fn for_level(self, level: DetailLevel) -> f32 {
        match level {
            DetailLevel::Detailed => self.detailed,
            DetailLevel::Compact => self.compact,
            _ => self.profile,
        }
    }
}

/// What the row height last allowed and the row multiple last answered, per
/// pane — the sticky state the row-side dead band is measured from. Candle
/// width keeps no memory: it is answered strictly every frame.
#[derive(Debug, Default)]
pub struct LevelMemory {
    row_level: Option<DetailLevel>,
    k: Option<i64>,
}

impl LevelMemory {
    /// Resolve zoom detail: the minimum of what the candle width allows, answered
    /// strictly (`compact_min`, `detailed_min`), and what the row height allows,
    /// held through a two-sided dead band against auto-fit jitter
    /// (`LEVEL_HYSTERESIS`, Marks/Profile the narrower `PROFILE_HYSTERESIS`).
    /// `floors` holds each level's row floor ([`RowFloors`]); the first
    /// frame takes the strict answer.
    pub fn resolve(
        &mut self,
        candle_width: f32,
        base_row_px: f32,
        floors: RowFloors,
        compact_min: f32,
        detailed_min: f32,
    ) -> DetailLevel {
        let by_row = |factor: f32| {
            level_for(
                f32::INFINITY,
                base_row_px * factor,
                floors,
                compact_min,
                detailed_min,
            )
        };
        let strict = by_row(1.0);
        let hysteresis = if matches!(
            (self.row_level, strict),
            (Some(DetailLevel::Profile), DetailLevel::Marks)
                | (Some(DetailLevel::Marks), DetailLevel::Profile)
        ) {
            PROFILE_HYSTERESIS
        } else {
            LEVEL_HYSTERESIS
        };
        let row_level = match self.row_level {
            // Only one level of jitter is sticky. Larger gaps can come from
            // stale auto-fit spans and must snap to the strict answer.
            Some(current) if (strict as i8 - current as i8).abs() > 1 => strict,
            Some(current) if strict < current => {
                if by_row(hysteresis) < current {
                    strict
                } else {
                    current
                }
            }
            Some(current) if strict > current => {
                if by_row(1.0 / hysteresis) >= strict {
                    strict
                } else {
                    current
                }
            }
            _ => strict,
        };
        self.row_level = Some(row_level);
        let by_width = level_for(
            candle_width,
            f32::INFINITY,
            floors,
            compact_min,
            detailed_min,
        );
        by_width.min(row_level)
    }

    /// The display multiple, with the same dead band the level has: the
    /// price auto-fit breathes with every new high of the live bar, and a ladder
    /// restructuring on every print is unreadable. The current `k` survives until
    /// it is 15% past failing its floor; a finer one needs 15% to spare.
    pub fn resolve_multiple(&mut self, base_row_px: f32, min_row_px: f32) -> Option<i64> {
        let strict = display_multiple(base_row_px, min_row_px);
        let snap_position = |k: i64| GROUP_SNAP.iter().position(|snap| *snap == k);
        let k = match (self.k, strict) {
            (Some(current), Some(strict_k)) if current != strict_k => {
                // Same one-step rule as the level: the dead band defends boundary jitter,
                // never a multiple wedged eras away, where the snap can leave the strict
                // answer exactly on its floor and the 15% margin would hold it forever.
                let one_step_apart = matches!(
                    (snap_position(current), snap_position(strict_k)),
                    (Some(a), Some(b)) if a.abs_diff(b) <= 1
                );
                if !one_step_apart {
                    strict_k
                } else if strict_k > current {
                    if base_row_px * current as f32 >= min_row_px / LEVEL_HYSTERESIS {
                        current
                    } else {
                        strict_k
                    }
                } else if base_row_px * strict_k as f32 >= min_row_px * LEVEL_HYSTERESIS {
                    strict_k
                } else {
                    current
                }
            }
            (_, strict) => strict?,
        };
        self.k = Some(k);
        Some(k)
    }
}

/// What `candle_width` and the *achievable* row height allow. A thin base row
/// is not a refusal: each level asks whether some multiple from [`GROUP_SNAP`]
/// reaches its row floor ([`RowFloors`]). `compact_min` and `detailed_min` are
/// the candle widths the two text levels start at.
#[must_use]
pub fn level_for(
    candle_width: f32,
    base_row_px: f32,
    floors: RowFloors,
    compact_min: f32,
    detailed_min: f32,
) -> DetailLevel {
    let row_reachable = |min_row: f32| display_multiple(base_row_px, min_row).is_some();
    if candle_width >= detailed_min && row_reachable(floors.detailed) {
        DetailLevel::Detailed
    } else if candle_width >= compact_min && row_reachable(floors.compact) {
        DetailLevel::Compact
    } else if candle_width >= PROFILE_MIN_WIDTH && row_reachable(floors.profile) {
        DetailLevel::Profile
    } else if candle_width >= MARKS_MIN_WIDTH {
        DetailLevel::Marks
    } else {
        DetailLevel::Off
    }
}

/// Where a style's Detailed starts, in the floors' units: the trader's ladder
/// entry width (`detailed_from_px`) carried to the style by its typographic
/// floor's ratio to the ladder's, never under the style's own `typographic`
/// floor. A width past the deepest zoom `detail_scale` allows is answered at
/// that zoom, so every style the registry offers stays drawable (pinned by
/// `every_style_is_reachable_at_some_zoom_and_every_detail_scale`).
#[must_use]
pub fn detailed_entry_width(typographic: f32, detailed_from_px: f32, detail_scale: f32) -> f32 {
    let configured = (typographic * detailed_from_px / DETAILED_MIN_WIDTH).max(typographic);
    configured.min(deepest_width(detail_scale))
}

/// Where Compact starts, in the floors' units: the trader's
/// `compact_from_px`, never past the ladder's Detailed entry (`detailed_from_px`)
/// and never past the deepest zoom `detail_scale` allows, so the legend's "numbers
/// at N× this width" always names a zoom the wheel can reach.
#[must_use]
pub fn compact_entry_width(compact_from_px: f32, detailed_from_px: f32, detail_scale: f32) -> f32 {
    compact_from_px
        .min(detailed_from_px)
        .min(deepest_width(detail_scale))
}

/// The level drawn at `candle_width` on screen, given the `scaled` level the
/// width over `detail_scale` earned: the POC dot (Marks) keeps its own floor
/// at every scale, so a raised scale never hides the POC at zoom-out.
#[must_use]
pub fn with_poc_floor(scaled: DetailLevel, candle_width: f32) -> DetailLevel {
    if candle_width >= MARKS_MIN_WIDTH {
        scaled.max(DetailLevel::Marks)
    } else {
        scaled
    }
}

/// The widest candle the zoom can reach, in the floors' units.
fn deepest_width(detail_scale: f32) -> f32 {
    crate::viewport::MAX_CANDLE_WIDTH / detail_scale.max(1e-3)
}

/// How many times taller the rows must draw before each capture-grid row is
/// its own row, for the legend's "single rows at N× height", rounded up to a
/// tenth, measured past [`LevelMemory::resolve_multiple`]'s dead band. `None`
/// when rows are not merged, when `k` is the coarsest-snap fallback, or past
/// [`MAX_SPLIT_HINT_STRETCH`].
#[must_use]
pub fn height_to_split(k: Option<i64>, base_row_px: f32, min_row_px: f32) -> Option<f32> {
    if k? <= 1 || base_row_px <= 0.0 {
        return None;
    }
    let taller = (min_row_px * LEVEL_HYSTERESIS / base_row_px * 10.0).ceil() / 10.0;
    (taller > 1.0 && taller <= MAX_SPLIT_HINT_STRETCH).then_some(taller)
}

/// The smallest snap multiple whose rows reach `min_row_px`, or `None` when
/// even the coarsest is too thin.
#[must_use]
pub fn display_multiple(base_row_px: f32, min_row_px: f32) -> Option<i64> {
    GROUP_SNAP
        .into_iter()
        .find(|k| base_row_px * (*k as f32) >= min_row_px)
}

/// How much of the candle body's fill survives at `candle_width`, `1.0`
/// (untouched) through `0.0` (outline only).
/// The body fades as the zoom crosses from Marks into Profile and Detailed:
/// fully opaque up to the Profile floor, gone by `fade_end`, the configured
/// Detailed entry (`body_fade_end_px`). Only applied while the layer is on.
pub fn candle_body_fade(candle_width: f32, fade_end: f32) -> f32 {
    let span = (fade_end - PROFILE_MIN_WIDTH).max(1.0);
    (1.0 - (candle_width - PROFILE_MIN_WIDTH) / span).clamp(0.0, 1.0)
}

/// The width required by quantity columns and their surrounding furniture.
pub fn detailed_width(columns: f32, furniture: f32) -> f32 {
    (columns * (QUANTITY_PX + QUANTITY_PADDING_PX / 2.0) + furniture) / TYPICAL_BODY_FRAC
}

#[cfg(test)]
#[path = "footprint_lod_tests.rs"]
mod footprint_lod_tests;
