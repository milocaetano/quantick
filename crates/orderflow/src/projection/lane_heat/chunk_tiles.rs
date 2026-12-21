//! The exact lane's past book, sealed in fixed market-time chunks.
//!
//! Contract: market time is cut into [`CHUNK_MS`] chunks aligned to zero. A
//! chunk is sealed once the book has passed its end: its runs are final
//! there. It is swept once into a tile over a price band around the window,
//! each band coloured on the scale in force when it began, never on what
//! the window shows, and kept under the chunk's span, the grouping, the
//! band and what colour reads ([`ColourKey`]). A frame places the sealed
//! chunks it shows from their tiles; only the open chunk, and a stretch the
//! history's floor cuts, are swept fresh. Every chunk, sealed or fresh,
//! draws at most [`ChunkCut::tile_cap`] of the bands the window shows of
//! it, strongest first in one order ([`rank`]), so sealing a chunk changes
//! nothing drawn: a band can leave only while its chunk is open, for a
//! stronger one there. So a pan along the lane builds
//! only the chunk it brings in, and a vertical pan inside the band builds
//! none. Tiles are a cache: the history's runs stay the store, and only
//! the chunks within a window of the lane's are kept. Owner: the live lane
//! (`lane_heat`).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::LiquidityHistory;
use crate::config::HeatmapConfig;
use crate::grouping::{EffectiveGrouping, GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::history::{CoverageSegment, HeatScale, RestingSide};
use crate::projection::heat_blocks::{ColourKey, restart_scale};
use crate::projection::heat_cells::{DraftCell, HeatKey, PriceRows, coloured};
use crate::projection::model::{HeatmapCell, PriceWindow};
use crate::timeline::BarTimeline;

/// A band's place in the order one sweep of the window lists its run in:
/// start (clipped to the window), end, generation, ask side, bucket.
pub(super) type Order = (i64, i64, u64, bool, Decimal);

/// The span of one sealed chunk of market time.
pub(crate) const CHUNK_MS: i64 = 30_000;

/// The tiles one chunk keeps at once, one per grouping or band, so a zoom
/// back finds them.
const TILES_PER_CHUNK: usize = 3;

/// One band of a sealed chunk: a run cut at the chunk's edges, coloured.
/// Its times are milliseconds after the chunk's start, which a
/// [`CHUNK_MS`] chunk keeps inside a `u16`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    generation: u64,
    price_bucket: Decimal,
    quantity: Decimal,
    from: u16,
    to: u16,
    side: RestingSide,
    intensity: f32,
    alpha: f32,
}

/// One sealed chunk's bands, in the sweep's order, and that order ranked by
/// the cell cap.
#[derive(Debug)]
struct Tile {
    grouping: EffectiveGrouping,
    /// The prices swept: a window inside them reads every row it shows.
    band: (Decimal, Decimal),
    colour: ColourKey,
    /// When the chunk's oldest band last changed size.
    oldest_since_ms: i64,
    /// [`restart_scale`] when the tile was built.
    restarted: Option<Option<HeatScale>>,
    bands: Vec<Band>,
    ranked: Vec<u32>,
}

impl Tile {
    /// Approximate bytes this tile holds.
    #[cfg(test)]
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.bands.len() * std::mem::size_of::<Band>()
            + self.ranked.len() * std::mem::size_of::<u32>()
    }
}

/// What a frame places its sealed chunks against.
pub(super) struct ChunkCut<'a> {
    pub(super) history: &'a LiquidityHistory,
    pub(super) config: &'a HeatmapConfig,
    pub(super) timeline: &'a BarTimeline,
    pub(super) grouping: EffectiveGrouping,
    pub(super) prices: PriceWindow,
    pub(super) key: HeatKey<'a>,
    pub(super) colour: ColourKey,
    /// The lane's window, its start raised to the retention floor.
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
}

impl ChunkCut<'_> {
    /// The most bands one chunk places: the window's cap over the chunks a
    /// lane of this span can show and one share for the current book,
    /// rounded up to a power of two, so the chunks never take the whole cap
    /// and a pan keeps the share. At least one: a cap below one band a
    /// chunk is then cut across the window (`lane_heat`).
    pub(super) fn tile_cap(&self) -> usize {
        let Some((lane_start_ms, lane_end_ms)) = self.timeline.lane_bounds_ms() else {
            return self.config.max_visible_cells;
        };
        let span = (lane_end_ms - lane_start_ms).max(0);
        let shown = usize::try_from((span + CHUNK_MS - 1) / CHUNK_MS + 2).unwrap_or(usize::MAX);
        (self.config.max_visible_cells / shown.next_power_of_two()).max(1)
    }
}

/// The sealed chunks a frame placed, and the stretches it left to a fresh
/// sweep, in time order, each inside one chunk: a run is cut and counted
/// fresh as a tile cuts and counts it.
#[derive(Debug, Default)]
pub(super) struct Sealed {
    /// The placed bands, each with its run's place in the sweep's order.
    pub(super) cells: Vec<(Order, HeatmapCell)>,
    /// Bands the chunks' cap left out.
    pub(super) dropped: usize,
    pub(super) fresh: Vec<(i64, i64)>,
}

/// The lane's sealed chunks, by chunk start, newest tile first.
#[derive(Debug, Default)]
pub(crate) struct ChunkTiles {
    /// The grouping and prices new tiles are swept over: the window's, and
    /// as much again above and below, kept while the window stays inside.
    band: Option<(EffectiveGrouping, Decimal, Decimal)>,
    tiles: BTreeMap<i64, Vec<Tile>>,
    /// Tiles built, ever.
    built: u64,
}

impl ChunkTiles {
    /// How many tiles were ever built.
    #[cfg(test)]
    pub(super) fn built(&self) -> u64 {
        self.built
    }

    /// How many tiles are kept, and their approximate bytes.
    #[cfg(test)]
    pub(super) fn held(&self) -> (usize, usize) {
        let tiles = self.tiles.values().flatten();
        (tiles.clone().count(), tiles.map(Tile::bytes).sum())
    }

    /// Place the chunks of `cut`'s window the book has passed, building the
    /// tiles none holds, and say which stretches are left to sweep.
    pub(super) fn place(&mut self, cut: &ChunkCut<'_>, rows: &mut PriceRows) -> Sealed {
        let history = cut.history;
        let whole = Sealed {
            fresh: split(cut.start_ms, cut.end_ms),
            ..Sealed::default()
        };
        // A stretch at or before the floor is evicted, or soon will be, and
        // retention or a cap restarted every standing run at its cutoff
        // (`restarted`): no tile is kept there.
        let restarted = history
            .book_eviction()
            .map(|eviction| eviction.retained_from_ms);
        let floor = [
            history.retention_start_ms(),
            history.runs_evicted_through_ms(),
            restarted,
        ]
        .into_iter()
        .flatten()
        .max();
        let restarted = restarted.unwrap_or(i64::MIN);
        let Some(sealed_ms) = history.latest_book_ms().map(|book| book.min(cut.end_ms)) else {
            self.tiles.clear();
            return whole;
        };
        let first = floor
            .map_or(i64::MIN, |floor| {
                (floor.div_euclid(CHUNK_MS) + 1) * CHUNK_MS
            })
            .max(cut.start_ms.div_euclid(CHUNK_MS) * CHUNK_MS);
        let last = sealed_ms.div_euclid(CHUNK_MS) * CHUNK_MS;
        self.evict(cut, floor);
        if first >= last || cut.end_ms <= cut.start_ms {
            return whole;
        }
        let mut sealed = Sealed {
            fresh: [(cut.start_ms, first), (last.max(cut.start_ms), cut.end_ms)]
                .into_iter()
                .flat_map(|(from, to)| split(from, to))
                .collect(),
            ..Sealed::default()
        };
        if !cut.config.show_liquidity {
            return sealed;
        }
        let band = self.band(cut);
        let tile_cap = cut.tile_cap();
        let x = lane_x(cut.timeline);
        for chunk_ms in (first..last).step_by(CHUNK_MS as usize) {
            let kept = self.tiles.entry(chunk_ms).or_default();
            let found = kept.iter().position(|tile| {
                tile.grouping == cut.grouping
                    && tile.colour == cut.colour
                    && tile.band.0 <= cut.prices.low
                    && cut.prices.high <= tile.band.1
                    && tile.restarted == restart_scale(history, restarted, tile.oldest_since_ms)
            });
            let tile = match found {
                Some(index) => kept.remove(index),
                None => {
                    self.built += 1;
                    build(cut, chunk_ms, band, restarted)
                }
            };
            let at = (chunk_ms, cut.start_ms);
            sealed.dropped += place(&tile, at, &x, rows, tile_cap, &mut sealed.cells);
            kept.insert(0, tile);
            kept.truncate(TILES_PER_CHUNK);
        }
        sealed
    }

    /// The prices a new tile is swept over: the held band while `cut`'s
    /// window stays inside it under the same grouping, else a new one.
    fn band(&mut self, cut: &ChunkCut<'_>) -> (Decimal, Decimal) {
        let PriceWindow { low, high } = cut.prices;
        match self.band {
            Some((grouping, from, to)) if grouping == cut.grouping && from <= low && high <= to => {
                (from, to)
            }
            _ => {
                let height = high - low;
                let (from, to) = (low - height, high + height);
                self.band = Some((cut.grouping, from, to));
                (from, to)
            }
        }
    }

    /// Drop the tiles at or before the floor and those farther than a
    /// window from the lane's.
    fn evict(&mut self, cut: &ChunkCut<'_>, floor: Option<i64>) {
        let reach = (cut.end_ms - cut.start_ms).max(CHUNK_MS);
        let from = (cut.start_ms - reach - CHUNK_MS).max(floor.map_or(i64::MIN, |floor| floor + 1));
        let to = cut.end_ms + reach;
        self.tiles
            .retain(|&chunk_ms, _| chunk_ms >= from && chunk_ms <= to);
    }
}

/// `[from_ms, to_ms)` cut at the chunks' edges; empty when it is.
fn split(from_ms: i64, to_ms: i64) -> Vec<(i64, i64)> {
    let mut stretches = Vec::new();
    let mut at_ms = from_ms;
    while at_ms < to_ms {
        let edge_ms = ((at_ms.div_euclid(CHUNK_MS) + 1) * CHUNK_MS).min(to_ms);
        stretches.push((at_ms, edge_ms));
        at_ms = edge_ms;
    }
    stretches
}

/// The tile of the chunk opening at `chunk_ms`, swept over `band`.
fn build(cut: &ChunkCut<'_>, chunk_ms: i64, band: (Decimal, Decimal), restarted: i64) -> Tile {
    let end_ms = chunk_ms + CHUNK_MS;
    let window = GroupingWindow {
        start_ms: chunk_ms,
        end_ms,
        open_run_end_ms: end_ms,
        price_low: band.0,
        price_high: band.1,
    };
    let runs = sweep(cut.history, cut.grouping, window);
    let oldest_since_ms = runs
        .iter()
        .map(|run| run.since_ms)
        .min()
        .unwrap_or(i64::MAX);
    let offset = |time_ms: i64| u16::try_from(time_ms - chunk_ms).unwrap_or(u16::MAX);
    let bands: Vec<Band> = runs
        .into_iter()
        .filter(|run| run.end_ms > run.start_ms)
        .map(|run| {
            let cell = coloured(
                DraftCell {
                    generation: run.generation,
                    side: run.side,
                    price_bucket: run.price_bucket,
                    quantity: run.quantity,
                    peak: run.peak,
                    x0: 0.0,
                    x1: 0.0,
                    y0: 0.0,
                    y1: 0.0,
                    at_ms: run.since_ms.max(restarted),
                    carried: false,
                    time_averaged: false,
                    current_book: false,
                    lead_span: None,
                },
                cut.key,
                cut.config,
            );
            Band {
                generation: run.generation,
                price_bucket: run.price_bucket,
                quantity: run.quantity,
                from: offset(run.start_ms),
                to: offset(run.end_ms),
                side: run.side,
                intensity: cell.intensity,
                alpha: cell.alpha,
            }
        })
        .collect();
    let mut ranked: Vec<u32> = (0..u32::try_from(bands.len()).unwrap_or(u32::MAX)).collect();
    ranked.sort_unstable_by_key(|&index| {
        let band = &bands[index as usize];
        rank(
            band.quantity,
            band.generation,
            band.price_bucket,
            chunk_ms + i64::from(band.from),
            band.side,
        )
    });
    Tile {
        grouping: cut.grouping,
        band,
        colour: cut.colour,
        oldest_since_ms,
        restarted: restart_scale(cut.history, restarted, oldest_since_ms),
        bands,
        ranked,
    }
}

/// Place `tile`'s bands the window shows into `cells`, at most `cap` of
/// them, strongest first, in the sweep's order; returns how many it left out.
fn place(
    tile: &Tile,
    (chunk_ms, from_ms): (i64, i64),
    x: &impl Fn(i64) -> f64,
    rows: &mut PriceRows,
    cap: usize,
    cells: &mut Vec<(Order, HeatmapCell)>,
) -> usize {
    let placed = |band: &Band, rows: &mut PriceRows| {
        let (y0, y1) = rows.get(band.price_bucket)?;
        let (start_ms, end_ms) = (
            chunk_ms + i64::from(band.from),
            chunk_ms + i64::from(band.to),
        );
        let (x0, x1) = (x(start_ms), x(end_ms));
        let order = (
            start_ms.max(from_ms),
            end_ms,
            band.generation,
            band.side == RestingSide::Ask,
            band.price_bucket,
        );
        (x1 > x0).then_some((
            order,
            HeatmapCell {
                generation: band.generation,
                side: band.side,
                price_bucket: band.price_bucket,
                quantity: band.quantity,
                x0,
                x1,
                y0,
                y1,
                intensity: band.intensity,
                alpha: band.alpha,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            },
        ))
    };
    let from = cells.len();
    cells.extend(tile.bands.iter().filter_map(|band| placed(band, rows)));
    let shown = cells.len() - from;
    if shown <= cap {
        return 0;
    }
    cells.truncate(from);
    let mut kept: Vec<u32> = Vec::with_capacity(cap);
    for &index in &tile.ranked {
        if kept.len() == cap {
            break;
        }
        if placed(&tile.bands[index as usize], rows).is_some() {
            kept.push(index);
        }
    }
    kept.sort_unstable();
    cells.extend(
        kept.into_iter()
            .filter_map(|index| placed(&tile.bands[index as usize], rows)),
    );
    shown - cap
}

/// The cell cap's order inside a chunk, a sealed one's and an open one's
/// alike: biggest quantity first, then generation, bucket, start and side,
/// which no two runs share.
fn rank(
    quantity: Decimal,
    generation: u64,
    price_bucket: Decimal,
    start_ms: i64,
    side: RestingSide,
) -> impl Ord {
    (
        Reverse(quantity),
        generation,
        price_bucket,
        start_ms,
        side == RestingSide::Ask,
    )
}

/// x on the lane of `timeline`, clamped to it.
fn lane_x(timeline: &BarTimeline) -> impl Fn(i64) -> f64 + '_ {
    |time_ms: i64| {
        timeline
            .locate_in_lane_clamped(time_ms)
            .map_or(0.0, |position| position.normalized)
    }
}

/// `runs`, swept fresh, cut as a sealed chunk is: of each chunk's runs the
/// window shows, the [`ChunkCut::tile_cap`] strongest; returns them, in
/// their order, and how many the cap left out.
pub(super) fn cap_fresh(
    cut: &ChunkCut<'_>,
    mut runs: Vec<VisualLiquidityRun>,
    rows: &mut PriceRows,
) -> (Vec<VisualLiquidityRun>, usize) {
    let cap = cut.tile_cap();
    let x = lane_x(cut.timeline);
    let mut shown: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (position, run) in runs.iter().enumerate() {
        if rows.get(run.price_bucket).is_some() && x(run.end_ms) > x(run.start_ms) {
            let chunk_ms = run.start_ms.div_euclid(CHUNK_MS) * CHUNK_MS;
            shown.entry(chunk_ms).or_default().push(position);
        }
    }
    let mut kept = vec![false; runs.len()];
    let mut dropped = 0;
    for (_, mut positions) in shown {
        if positions.len() > cap {
            dropped += positions.len() - cap;
            positions.sort_unstable_by_key(|&position| {
                let run = &runs[position];
                rank(
                    run.quantity,
                    run.generation,
                    run.price_bucket,
                    run.start_ms,
                    run.side,
                )
            });
            positions.truncate(cap);
        }
        for position in positions {
            kept[position] = true;
        }
    }
    let mut kept = kept.into_iter();
    runs.retain(|_| kept.next().unwrap_or(false));
    (runs, dropped)
}

/// The runs [`sweep_grouped_runs`] draws over `window`, read at once.
pub(super) fn sweep(
    history: &LiquidityHistory,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
) -> Vec<VisualLiquidityRun> {
    sweep_grouped_runs(
        history.runs_intersecting(window.start_ms, window.end_ms),
        std::iter::empty::<&CoverageSegment>(),
        grouping,
        window,
    )
    .runs
}

#[cfg(test)]
#[path = "chunk_tiles_tests.rs"]
mod tests;
