//! How a resting run becomes a band, and where the book is missing: the one
//! rule the live frame and a tape held in the past both cut their bands and
//! gaps by, so the two cannot drift apart.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use rust_decimal::prelude::ToPrimitive as _;

use super::model::{
    BEFORE_CAPTURE, GapPrimitive, HISTORY_EVICTED, HeatmapCell, PriceWindow, exact_keys,
    keep_ranked,
};
use crate::config::theme::PRESENCE_INTENSITY;
use crate::config::{HeatmapConfig, IntensityMode};
use crate::grouping::EffectiveGrouping;
use crate::history::{LiquidityHistory, RestingSide};

/// A band before it is coloured: the scale is read from all of them first.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DraftCell {
    pub(super) generation: u64,
    pub(super) side: RestingSide,
    pub(super) price_bucket: Decimal,
    pub(super) quantity: Decimal,
    /// Its largest base level ([`crate::grouping::VisualLiquidityRun::peak`]):
    /// what [`HeatKey`] colours it by.
    pub(super) peak: Decimal,
    pub(super) x0: f64,
    pub(super) x1: f64,
    pub(super) y0: f64,
    pub(super) y1: f64,
    /// When the band's size last changed
    /// ([`crate::grouping::VisualLiquidityRun::since_ms`]): the instant whose
    /// scale colours it ([`LiquidityHistory::heat_scale_at`]).
    pub(super) at_ms: i64,
    /// Past the last confirmation, carried to the live edge.
    pub(super) carried: bool,
    pub(super) time_averaged: bool,
    /// Read from the current book ([`super::lane_heat::book_is_current`]).
    pub(super) current_book: bool,
    /// [`HeatmapCell::lead_span`].
    pub(super) lead_span: Option<(f64, f64)>,
}

/// The `(y0, y1)` rows of the bucket at `price_bucket`, clipped to `prices`;
/// `None` when nothing of it is inside them.
pub(super) fn bucket_rows(
    price_bucket: Decimal,
    grouping: EffectiveGrouping,
    prices: PriceWindow,
) -> Option<(f64, f64)> {
    let low = price_bucket.max(prices.low);
    let high = (price_bucket + grouping.bucket_width).min(prices.high);
    let (y0, y1) = (prices.y(high)?, prices.y(low)?);
    (y1 > y0).then_some((y0, y1))
}

/// A price row is identical for every interval at that level in this projection.
/// Keep its exact Decimal conversion once, including an off-screen result.
pub(super) struct PriceRows {
    grouping: EffectiveGrouping,
    prices: PriceWindow,
    rows: BTreeMap<Decimal, Option<(f64, f64)>>,
}

impl PriceRows {
    pub(super) fn new(grouping: EffectiveGrouping, prices: PriceWindow) -> Self {
        Self {
            grouping,
            prices,
            rows: BTreeMap::new(),
        }
    }

    pub(super) fn get(&mut self, bucket: Decimal) -> Option<(f64, f64)> {
        *self
            .rows
            .entry(bucket)
            .or_insert_with(|| bucket_rows(bucket, self.grouping, self.prices))
    }
}

/// The quantity a band reads full against: the drawn runs' 99th percentile,
/// or the trader's pinned maximum.
pub(super) fn liquidity_reference(
    config: &HeatmapConfig,
    quantities: impl Iterator<Item = Decimal>,
) -> Decimal {
    match config.intensity_mode {
        IntensityMode::VisibleP99 => percentile_99(quantities),
        IntensityMode::Fixed(maximum) => maximum,
    }
}

pub(super) fn percentile_99(values: impl Iterator<Item = Decimal>) -> Decimal {
    let mut positive: Vec<Decimal> = values
        .filter(|quantity| *quantity > Decimal::ZERO)
        .collect();
    if positive.is_empty() {
        return Decimal::ZERO;
    }
    let rank = (99 * positive.len()).div_ceil(100);
    *positive.select_nth_unstable(rank.saturating_sub(1)).1
}

/// What a projection colours its bands against: the scale `scales`' book
/// had in force when a band began, read on the band's largest base level,
/// or the pre-existing `reference` without a history or before its book
/// was measured.
#[derive(Debug, Clone, Copy)]
pub(super) struct HeatKey<'a> {
    pub(super) reference: Decimal,
    pub(super) scales: Option<&'a LiquidityHistory>,
    /// How many capture levels a row is ranked among
    /// ([`HeatScale::row_band`](super::HeatScale::row_band)):
    /// [`row_levels`].
    pub(super) row_levels: u32,
}

/// The capture levels one display row of `grouping` is ranked among: all
/// it groups when the asset's heat profile ranks rows
/// ([`crate::HeatProfile::rank_rows`]), else one, so a row reads as its
/// largest level alone.
pub(super) fn row_levels(config: &HeatmapConfig, grouping: EffectiveGrouping) -> u32 {
    if config.heat_profile.rank_rows {
        grouping.multiple.max(1)
    } else {
        1
    }
}

impl HeatKey<'_> {
    /// The ramp position of a band that last changed at `at_ms`, holding
    /// `quantity`, whose largest base level holds `peak`: the peak ranked
    /// on the scale in force then as that level alone ranks
    /// ([`HeatScale::band`](super::HeatScale::band)), since a wall averaged
    /// over a wide band of dust would never read full; never below the
    /// presence band while anything rests there. `gamma` bends only the
    /// pre-existing reference path: the measured scale places sizes by rank.
    pub(super) fn intensity(
        &self,
        at_ms: i64,
        quantity: Decimal,
        peak: Decimal,
        gamma: f32,
    ) -> f32 {
        if quantity <= Decimal::ZERO {
            return 0.0;
        }
        match self.scales.and_then(|history| history.heat_scale_at(at_ms)) {
            Some(scale) => scale.row_intensity(peak.to_f64().unwrap_or(0.0), self.row_levels),
            None => super::normalized_log_intensity(quantity, self.reference, gamma)
                .max(PRESENCE_INTENSITY),
        }
    }
}

/// Colour `drafts` against `key`, keeping the strongest walls when
/// there are more than the cap allows. Returns the bands and how many the
/// cap dropped. Hidden heat drops nothing: the trader chose to hide it.
pub(super) fn finish_cells(
    drafts: Vec<DraftCell>,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
) -> (Vec<HeatmapCell>, usize) {
    finish_with_priority(drafts, key, config, false)
}

/// [`finish_cells`] for the live lane: an averaged lane, where only the
/// current book and the newest stretch are exact, keeps the current book's
/// rows first and the newest bands next (`current_first`). Without averaging
/// the current rows compete with the lane's runs like any band.
pub(super) fn finish_with_priority(
    mut drafts: Vec<DraftCell>,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
    current_first: bool,
) -> (Vec<HeatmapCell>, usize) {
    if !config.show_liquidity {
        drafts.clear();
    }
    let dropped = drafts.len().saturating_sub(config.max_visible_cells);
    if dropped > 0 {
        keep_strongest(&mut drafts, config.max_visible_cells, current_first);
    }
    let cells = drafts
        .into_iter()
        .map(|draft| coloured(draft, key, config))
        .collect();
    (cells, dropped)
}

/// `draft` coloured against `key`: a band of its own, whatever else is drawn.
pub(super) fn coloured(draft: DraftCell, key: HeatKey<'_>, config: &HeatmapConfig) -> HeatmapCell {
    let mut cell = HeatmapCell {
        generation: draft.generation,
        side: draft.side,
        price_bucket: draft.price_bucket,
        quantity: draft.quantity,
        x0: draft.x0,
        x1: draft.x1,
        y0: draft.y0,
        y1: draft.y1,
        intensity: 0.0,
        alpha: 0.0,
        carried: draft.carried,
        time_averaged: draft.time_averaged,
        current_book: draft.current_book,
        lead_span: draft.lead_span,
    };
    recolour(&mut cell, draft.at_ms, draft.peak, key, config);
    cell
}

/// Colour `cell` against `key` as [`coloured`] does its draft: a band dated
/// `at_ms` whose largest base level holds `peak`.
pub(super) fn recolour(
    cell: &mut HeatmapCell,
    at_ms: i64,
    peak: Decimal,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
) {
    cell.intensity = key.intensity(at_ms, cell.quantity, peak, config.gamma);
    cell.alpha = cell.intensity
        * config.opacity
        * if cell.carried {
            super::CARRIED_BOOK_ALPHA
        } else {
            1.0
        };
}

/// [`finish_cells`] of bands already [`coloured`]: the cap ranks a band by
/// what it keeps of its draft, so colouring first keeps the same bands in
/// the same order.
pub(super) fn finish_coloured(cells: &mut Vec<HeatmapCell>, config: &HeatmapConfig) {
    if !config.show_liquidity {
        cells.clear();
    }
    if cells.len() > config.max_visible_cells {
        keep_strongest(cells, config.max_visible_cells, false);
    }
}

/// The cell cap's order wherever bands compete for it: biggest quantity
/// first, then generation, bucket and start (where the band begins), then
/// `tie`. `Q` is the decimal or its [`super::model::DecimalKey`] key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CapKey<Q, T> {
    pub(super) quantity: Reverse<Q>,
    pub(super) generation: u64,
    pub(super) bucket: Q,
    pub(super) start: i64,
    pub(super) tie: T,
}

impl<Q, T> CapKey<Q, T> {
    pub(super) fn new(quantity: Q, generation: u64, bucket: Q, start: i64, tie: T) -> Self {
        Self {
            quantity: Reverse(quantity),
            generation,
            bucket,
            start,
            tie,
        }
    }
}

/// Keep the `limit` drafts the cap ranks first, in its order. The original
/// position breaks equal ranks, so ties at the cap preserve side, geometry
/// and carried/observed provenance. With `current_first` the current book's
/// rows lead, then the newest bands; exact rows lead averaged ones.
fn keep_strongest<T: Ranked>(drafts: &mut Vec<T>, limit: usize, current_first: bool) {
    keep_by_rank(drafts, limit, current_first, T::ranked);
}

/// [`keep_strongest`] of `items`, each ranked as `rank` reads it: the one
/// owner of the cap's order, each key computed once.
fn keep_by_rank<T>(
    items: &mut Vec<T>,
    limit: usize,
    current_first: bool,
    rank: impl Fn(&T) -> Rank,
) {
    let rank = &rank;
    let quantities = exact_keys(items.iter().map(|item| rank(item).quantity));
    let buckets = exact_keys(items.iter().map(|item| rank(item).price_bucket));
    keep_ranked(items, limit, |index, item| {
        let band = rank(item);
        let lead = (
            current_first && !band.current_book,
            band.time_averaged,
            Reverse(if current_first { total_key(band.x1) } else { 0 }),
        );
        (lead, band.cap_key(quantities[index], buckets[index], ()))
    });
}

/// What the cell cap reads of a band, drafted or coloured.
struct Rank {
    current_book: bool,
    time_averaged: bool,
    x0: f64,
    x1: f64,
    quantity: Decimal,
    generation: u64,
    price_bucket: Decimal,
}

impl Rank {
    /// The cap's order after the current book and averaging: `quantity` and
    /// `bucket` are the band's, as decimals or their exact keys.
    fn cap_key<Q, T>(&self, quantity: Q, bucket: Q, tie: T) -> CapKey<Q, T> {
        CapKey::new(quantity, self.generation, bucket, total_key(self.x0), tie)
    }
}

trait Ranked {
    fn ranked(&self) -> Rank;
}

/// Drafts and coloured bands share the fields the cap reads.
macro_rules! ranked {
    ($($band:ty),*) => {$(
        impl Ranked for $band {
            fn ranked(&self) -> Rank {
                Rank {
                    current_book: self.current_book,
                    time_averaged: self.time_averaged,
                    x0: self.x0,
                    x1: self.x1,
                    quantity: self.quantity,
                    generation: self.generation,
                    price_bucket: self.price_bucket,
                }
            }
        }
    )*};
}
ranked!(DraftCell, HeatmapCell);

/// Where [`finish_coloured`] ranks `cell` among bands with no current book
/// and no averaging, as a held tape's are: the cap's order, `tie` ordering
/// equal ranks as the cell's place among the drafts does.
pub(super) fn held_cap_key<T>(cell: &HeatmapCell, tie: T) -> CapKey<Decimal, T> {
    debug_assert!(!cell.current_book && !cell.time_averaged);
    cell.ranked().cap_key(cell.quantity, cell.price_bucket, tie)
}

/// Sort `items`, in their order among the drafts, by [`held_cap_key`] of
/// their `cell`s, that order breaking equal ranks: the cap's order.
pub(super) fn rank_held<T>(items: &mut Vec<T>, cell: impl Fn(&T) -> &HeatmapCell) {
    let limit = items.len();
    keep_by_rank(items, limit, false, |item| cell(item).ranked());
}

/// `value` as an integer ordered as [`f64::total_cmp`] orders it.
fn total_key(value: f64) -> i64 {
    let bits = value.to_bits() as i64;
    bits ^ (((bits >> 63) as u64) >> 1) as i64
}

/// Where the book is missing over `[start_ms, end_ms)`, located by `locate`:
/// the coverage gaps inside it, and the stretch before the first book this
/// session captured — all of it when none was. Sorted left to right.
pub(super) fn book_gaps(
    history: &LiquidityHistory,
    start_ms: i64,
    end_ms: i64,
    locate: impl Fn(i64) -> Option<f64>,
) -> Vec<GapPrimitive> {
    let mut gaps: Vec<GapPrimitive> = history
        .coverage_gaps()
        .filter_map(|gap| {
            let gap_end = gap.end_ms.unwrap_or(end_ms);
            if gap_end <= start_ms || gap.start_ms >= end_ms {
                return None;
            }
            let x0 = locate(gap.start_ms.max(start_ms))?;
            let x1 = locate(gap_end.min(end_ms))?;
            (x1 > x0).then(|| GapPrimitive {
                from_generation: gap.from_generation,
                to_generation: gap.to_generation,
                x0,
                x1,
                reason: gap.reason.clone(),
                lead_span: None,
            })
        })
        .collect();
    // Prints can precede the first captured snapshot: that absence is a mark,
    // never a transparent stretch that reads as an empty book. Where retention
    // or a cap evicted the front of the book, that stretch says so instead.
    let kept_from = match history.coverage_segments().next() {
        Some(first) if first.start_ms > start_ms => Some((Some(first.generation), first.start_ms)),
        None => Some((None, end_ms)),
        Some(_) => None,
    };
    if let Some((to_generation, kept_from)) = kept_from {
        let evicted_from = history
            .book_eviction()
            .filter(|eviction| to_generation.is_none() || eviction.retained_from_ms >= kept_from)
            .map_or(kept_from, |eviction| eviction.captured_from_ms);
        for (from, to, reason) in [
            (start_ms, evicted_from, BEFORE_CAPTURE),
            (evicted_from.max(start_ms), kept_from, HISTORY_EVICTED),
        ] {
            let (from, to) = (from.max(start_ms), to.min(end_ms));
            if to <= from {
                continue;
            }
            let located = if to_generation.is_none() && from == start_ms && to == end_ms {
                Some((0.0, 1.0))
            } else {
                locate(from).zip(locate(to))
            };
            if let Some((x0, x1)) = located.filter(|(x0, x1)| x1 > x0) {
                gaps.push(GapPrimitive {
                    from_generation: None,
                    to_generation,
                    x0,
                    x1,
                    reason: reason.to_owned(),
                    lead_span: None,
                });
            }
        }
    }
    gaps.sort_by(|a, b| a.x0.total_cmp(&b.x0).then_with(|| a.x1.total_cmp(&b.x1)));
    gaps
}

#[cfg(test)]
mod tests;
