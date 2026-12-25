//! How a resting run becomes a band, and where the book is missing: the one
//! rule the live frame and a tape held in the past both cut their bands and
//! gaps by, so the two cannot drift apart.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use rust_decimal::prelude::ToPrimitive as _;

use super::model::{
    BEFORE_CAPTURE, DecimalKey, GapPrimitive, HISTORY_EVICTED, HeatmapCell, PriceWindow,
    exact_keys, keep_ranked,
};
use crate::LiquidityHistory;
use crate::config::HeatmapConfig;
use crate::config::theme::PRESENCE_INTENSITY;
use crate::grouping::EffectiveGrouping;
use crate::history::RestingSide;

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
    /// Read from the current book.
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

/// What a projection colours its bands against: the scale `scales`' book
/// had in force when a band began, read on the band's largest base level.
/// That scale was measured from the book up to then, so a band's colour is
/// fixed when it seals: nothing drawn beside it, no pan or zoom, and no
/// later book recolours it.
#[derive(Debug, Clone, Copy)]
pub(super) struct HeatKey<'a> {
    pub(super) scales: &'a LiquidityHistory,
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
    /// presence band while anything rests there. Before any book was
    /// measured a band reads the presence band: never a reference taken
    /// from what else is drawn, which a pan would move.
    pub(super) fn intensity(&self, at_ms: i64, quantity: Decimal, peak: Decimal) -> f32 {
        if quantity <= Decimal::ZERO {
            return 0.0;
        }
        self.scales
            .heat_scale_at(at_ms)
            .map_or(PRESENCE_INTENSITY, |scale| {
                scale.row_intensity(peak.to_f64().unwrap_or(0.0), self.row_levels)
            })
    }
}

/// Colour `drafts` against `key`, keeping the `limit` strongest walls when
/// there are more. Returns the bands and how many the cap dropped. Hidden
/// heat drops nothing: the trader chose to hide it.
pub(super) fn finish_capped(
    drafts: Vec<DraftCell>,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
    limit: usize,
) -> (Vec<HeatmapCell>, usize) {
    finish_limited(drafts, key, config, false, limit)
}

/// [`finish_capped`] at the window's cap for the live lane: an averaged lane, where only the
/// current book and the newest stretch are exact, keeps the current book's
/// rows first and the newest bands next (`current_first`). Without averaging
/// the current rows compete with the lane's runs like any band.
pub(super) fn finish_with_priority(
    drafts: Vec<DraftCell>,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
    current_first: bool,
) -> (Vec<HeatmapCell>, usize) {
    finish_limited(drafts, key, config, current_first, config.max_visible_cells)
}

fn finish_limited(
    mut drafts: Vec<DraftCell>,
    key: HeatKey<'_>,
    config: &HeatmapConfig,
    current_first: bool,
    limit: usize,
) -> (Vec<HeatmapCell>, usize) {
    if !config.show_liquidity {
        drafts.clear();
    }
    let dropped = drafts.len().saturating_sub(limit);
    if dropped > 0 {
        keep_strongest(&mut drafts, limit, current_first);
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
    cell.intensity = key.intensity(draft.at_ms, draft.quantity, draft.peak);
    cell.alpha = cell.intensity * config.opacity;
    cell
}

/// [`finish_capped`] of bands already [`coloured`]: the cap ranks a band by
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

/// Keep the `limit` drafts the cap ranks first, in its order. The original
/// position breaks equal ranks, so ties at the cap preserve side, geometry
/// and carried/observed provenance. With `current_first` the current book's
/// rows lead, then the newest bands; exact rows lead averaged ones.
fn keep_strongest<T: Ranked>(drafts: &mut Vec<T>, limit: usize, current_first: bool) {
    let strength = strength(drafts, current_first);
    keep_ranked(drafts, limit, strength);
}

/// The positions of the `limit` drafts the cap ranks first, in its order.
pub(super) fn strongest_first(drafts: &[DraftCell], limit: usize) -> Vec<usize> {
    let strength = strength(drafts, false);
    let ranks = drafts.iter().enumerate();
    let mut ranks: Vec<_> = ranks.map(|(at, band)| (strength(at, band), at)).collect();
    if limit < ranks.len() {
        ranks.select_nth_unstable(limit);
        ranks.truncate(limit);
    }
    ranks.sort_unstable();
    ranks.into_iter().map(|(_, at)| at).collect()
}

/// The cap's key of each of `drafts` by its position.
fn strength<T: Ranked>(
    drafts: &[T],
    current_first: bool,
) -> impl Fn(usize, &T) -> Strength + use<T> {
    let quantities = exact_keys(drafts.iter().map(|band| band.ranked().quantity));
    let buckets = exact_keys(drafts.iter().map(|band| band.ranked().price_bucket));
    move |index, band| {
        let band = band.ranked();
        (
            current_first && !band.current_book,
            band.time_averaged,
            Reverse(if current_first { total_key(band.x1) } else { 0 }),
            Reverse(quantities[index]),
            band.generation,
            buckets[index],
            total_key(band.x0),
        )
    }
}

type Strength = (
    bool,
    bool,
    Reverse<i64>,
    Reverse<DecimalKey>,
    u64,
    DecimalKey,
    i64,
);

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

/// `value` as an integer ordered as [`f64::total_cmp`] orders it.
fn total_key(value: f64) -> i64 {
    let bits = value.to_bits() as i64;
    bits ^ (((bits >> 63) as u64) >> 1) as i64
}

/// Where the book is missing over `[start_ms, end_ms)`, located by `locate`:
/// the coverage gaps inside it, and the stretch before the first book this
/// session captured — all of it when none was. Sorted left to right. Heat kept
/// from `held_from_ms` on, book evicted since, is not marked as evicted.
pub(super) fn book_gaps(
    history: &LiquidityHistory,
    start_ms: i64,
    end_ms: i64,
    held_from_ms: Option<i64>,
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
        let evicted_to = held_from_ms.map_or(kept_from, |held| held.min(kept_from));
        for (from, to, reason) in [
            (start_ms, evicted_from, BEFORE_CAPTURE),
            (evicted_from.max(start_ms), evicted_to, HISTORY_EVICTED),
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
