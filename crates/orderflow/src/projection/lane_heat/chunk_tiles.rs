//! The recorded book, sealed in fixed market-time chunks: the one reader of
//! the exact live lane and of a tape held in the past.
//!
//! Contract: market time is cut into [`CHUNK_MS`] chunks aligned to zero. A
//! chunk is sealed once the book has passed its end: its runs are final
//! there. It is swept once into a tile over a price band around the window,
//! each band coloured on the scale in force when it began, never on what
//! the window shows, and kept under the chunk's span, the grouping, the
//! band and what colour reads ([`ColourKey`]). Retention truncating the
//! history behind a sealed chunk never recolours it while its tile is kept. A read places the sealed
//! chunks its window touches from their tiles; only the open chunk, and a
//! stretch the history's floor cuts, are swept fresh. Every chunk, sealed or
//! fresh, draws at most [`ChunkCut::tile_cap`] of its bands on the window's
//! rows, strongest first in one order ([`rank`]), whatever part of it the
//! window shows: sealing a chunk or sliding the window changes nothing
//! drawn, and a band can leave only while its chunk is open, for a stronger
//! one there. So the same window reads the same bands live or held, a pan
//! builds only the chunks no read built before, and a vertical pan inside
//! the band builds none. Tiles are a cache of at most [`MAX_KEPT_BANDS`],
//! least recently read out first, so a price zoom left behind goes before
//! time still read: the history's runs stay the store, and a tile read again
//! after it went is built from them, on the scale they still hold. Owner:
//! the live lane (`lane_heat`), which lends it to the held book
//! (`tape/held/past_book.rs`).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::LiquidityHistory;
use crate::cache_epoch::CacheEpoch;
use crate::config::HeatmapConfig;
use crate::grouping::{EffectiveGrouping, GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::history::{CoverageSegment, RestingSide};
use crate::projection::heat_blocks::{ColourKey, run_draft, settled_settings};
use crate::projection::heat_cells::{HeatKey, PriceRows, coloured, row_levels};
use crate::projection::model::{HeatmapCell, PriceWindow};

/// A band's place in the order one sweep of the window lists its run in:
/// start (clipped to the window), end, generation, ask side, bucket.
pub(in crate::projection) type Order = (i64, i64, u64, bool, Decimal);

/// `run`'s [`Order`].
pub(in crate::projection) fn order_of(run: &VisualLiquidityRun) -> Order {
    let ask = run.side == RestingSide::Ask;
    (
        run.start_ms,
        run.end_ms,
        run.generation,
        ask,
        run.price_bucket,
    )
}

/// The span of one sealed chunk of market time.
pub(crate) const CHUNK_MS: i64 = 30_000;

/// The tiles one chunk keeps at once, one per grouping or band, so a zoom
/// back finds them.
const TILES_PER_CHUNK: usize = 3;

/// The bands kept over all tiles, about 70 MB: at one zoom, three hours of a
/// full-depth WIN book (about 3,300 bands a chunk) and longer of a thinner
/// one. The widest window (30 min) held beside live reads about half of it.
const MAX_KEPT_BANDS: usize = 1_200_000;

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
    bands: Vec<Band>,
    ranked: Vec<u32>,
    /// The read that last placed it.
    read: u64,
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

/// The window a read places the book's chunks on.
pub(in crate::projection) struct ChunkCut<'a> {
    history: &'a LiquidityHistory,
    grouping: EffectiveGrouping,
    prices: PriceWindow,
    /// The market time the tape shows, which shares the cell cap out.
    window_ms: i64,
    /// What is read, its start raised to the retention floor.
    start_ms: i64,
    end_ms: i64,
    /// Where a run still open is drawn to.
    open_run_end_ms: i64,
}

impl<'a> ChunkCut<'a> {
    pub(in crate::projection) fn new(
        history: &'a LiquidityHistory,
        (grouping, prices): (EffectiveGrouping, PriceWindow),
        window_ms: i64,
        (start_ms, end_ms): (i64, i64),
        open_run_end_ms: i64,
    ) -> Self {
        let start_ms = history
            .retention_start_ms()
            .map_or(start_ms, |retained| retained.max(start_ms));
        Self {
            history,
            grouping,
            prices,
            window_ms,
            start_ms,
            end_ms,
            open_run_end_ms,
        }
    }

    fn config(&self) -> &'a HeatmapConfig {
        self.history.config()
    }

    pub(in crate::projection) fn heat_key(&self) -> HeatKey<'a> {
        HeatKey {
            scales: self.history,
            row_levels: row_levels(self.config(), self.grouping),
        }
    }

    /// The most bands one chunk places: the window's cap over the chunks a
    /// tape of this span can show and one share for the current book,
    /// rounded up to a power of two, so the chunks never take the whole cap
    /// and a pan keeps the share. At least one: a cap below one band a
    /// chunk is then cut across the window (`lane_heat`).
    fn tile_cap(&self) -> usize {
        let span = self.window_ms.max(0);
        let shown = usize::try_from((span + CHUNK_MS - 1) / CHUNK_MS + 2).unwrap_or(usize::MAX);
        (self.config().max_visible_cells / shown.next_power_of_two()).max(1)
    }

    /// The runs of `stretches`, each inside one chunk, swept fresh and
    /// capped as their chunk's tile is, then cut at the window's start; adds
    /// what the cap left out to `dropped`.
    fn sweep_fresh(
        &self,
        stretches: impl IntoIterator<Item = (i64, i64)>,
        rows: &mut PriceRows,
        dropped: &mut usize,
    ) -> Vec<VisualLiquidityRun> {
        let mut fresh = Vec::new();
        for (from_ms, to_ms) in stretches {
            let window = GroupingWindow {
                start_ms: from_ms,
                end_ms: to_ms,
                open_run_end_ms: self.open_run_end_ms,
                price_low: self.prices.low,
                price_high: self.prices.high,
            };
            let mut runs = sweep(self.history, self.grouping, window);
            runs.retain(|run| run.end_ms > run.start_ms && rows.get(run.price_bucket).is_some());
            let ranked = |&at: &usize| {
                let run: &VisualLiquidityRun = &runs[at];
                rank(
                    run.quantity,
                    run.generation,
                    run.price_bucket,
                    run.start_ms,
                    run.side,
                )
            };
            let cap = self.tile_cap();
            let mut kept: Vec<usize> = (0..runs.len()).collect();
            if kept.len() > cap {
                *dropped += kept.len() - cap;
                kept.sort_unstable_by_key(ranked);
                kept.truncate(cap);
                kept.sort_unstable();
            }
            fresh.extend(kept.into_iter().filter_map(|at| {
                let mut run = runs[at].clone();
                run.start_ms = run.start_ms.max(self.start_ms);
                (run.end_ms > run.start_ms).then_some(run)
            }));
        }
        // The cut at the window's start moved runs in the order.
        fresh.sort_by_key(order_of);
        fresh
    }
}

/// What a read placed: the sealed chunks' bands, and the rest of the
/// window's runs, swept fresh.
#[derive(Debug, Default)]
pub(in crate::projection) struct ChunkRead {
    /// The placed bands, each with its run's place in the sweep's order.
    pub(in crate::projection) cells: Vec<(Order, HeatmapCell)>,
    pub(in crate::projection) fresh: Vec<VisualLiquidityRun>,
    /// Bands the chunks' cap left out.
    pub(in crate::projection) dropped: usize,
}

/// The sealed chunks, by chunk start.
#[derive(Debug, Default)]
pub(crate) struct ChunkTiles {
    /// The grouping and prices new tiles are swept over: the window's, and
    /// as much again above and below, kept while the window stays inside.
    band: Option<(EffectiveGrouping, Decimal, Decimal)>,
    /// Each chunk's tiles, newest first.
    chunks: BTreeMap<i64, Vec<Tile>>,
    /// Reads made, which orders the tiles by when they were last placed.
    reads: u64,
    /// Tiles built, ever.
    built: u64,
}

impl ChunkTiles {
    /// How many tiles were ever built.
    pub(crate) fn built(&self) -> u64 {
        self.built
    }

    /// How many tiles are kept, and their approximate bytes.
    #[cfg(test)]
    pub(super) fn held(&self) -> (usize, usize) {
        let tiles = self.chunks.values().flatten();
        (tiles.clone().count(), tiles.map(Tile::bytes).sum())
    }

    /// Place the chunks of `cut`'s window the book has passed at `x`,
    /// building the tiles none holds, and sweep the rest of the window.
    pub(in crate::projection) fn read(
        &mut self,
        cut: &ChunkCut<'_>,
        rows: &mut PriceRows,
        x: impl Fn(i64) -> f64,
    ) -> ChunkRead {
        let history = cut.history;
        let mut read = ChunkRead::default();
        if cut.end_ms <= cut.start_ms || !cut.config().show_liquidity {
            return read;
        }
        // A stretch at or before the floor is evicted, or soon will be: no
        // tile is kept there.
        let floor = [
            history.retention_start_ms(),
            history.runs_evicted_through_ms(),
            history
                .book_eviction()
                .map(|eviction| eviction.retained_from_ms),
        ]
        .into_iter()
        .flatten()
        .max();
        // Whole chunks, whatever part of the first and last the window shows:
        // the cap ranks what the chunk holds.
        let opens_ms = history
            .retention_start_ms()
            .unwrap_or(i64::MIN)
            .max(chunk_of(cut.start_ms));
        let ends_ms = chunk_of(cut.end_ms - 1) + CHUNK_MS;
        let last = history
            .latest_book_ms()
            .map_or(opens_ms, |book| chunk_of(book).min(ends_ms));
        let first = floor
            .map_or(i64::MIN, |floor| chunk_of(floor) + CHUNK_MS)
            .max(chunk_of(cut.start_ms));
        self.reads += 1;
        if let Some(floor) = floor {
            self.chunks.retain(|&chunk_ms, _| chunk_ms > floor);
        }
        let (first, last) = if first < last {
            (first, last)
        } else {
            (ends_ms, ends_ms)
        };
        let stretches = split(opens_ms, first).chain(split(last, ends_ms));
        read.fresh = cut.sweep_fresh(stretches, rows, &mut read.dropped);
        if first == last {
            return read;
        }
        let band = self.band(cut);
        let colour = ColourKey::of(
            history,
            CacheEpoch::of(history, &settled_settings(cut.config())),
        );
        for chunk_ms in (first..last).step_by(CHUNK_MS as usize) {
            let tiles = self.chunks.entry(chunk_ms).or_default();
            let found = tiles.iter().position(|tile| {
                tile.grouping == cut.grouping
                    && tile.colour == colour
                    && tile.band.0 <= cut.prices.low
                    && cut.prices.high <= tile.band.1
            });
            let mut tile = match found {
                Some(index) => tiles.remove(index),
                None => {
                    self.built += 1;
                    build(cut, chunk_ms, (band, colour))
                }
            };
            read.dropped += place(
                &tile,
                (chunk_ms, cut.start_ms),
                &x,
                rows,
                cut.tile_cap(),
                &mut read.cells,
            );
            tile.read = self.reads;
            tiles.insert(0, tile);
            tiles.truncate(TILES_PER_CHUNK);
        }
        self.evict(MAX_KEPT_BANDS);
        read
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

    /// Drop the tiles least recently read until at most `max_bands` bands
    /// are kept; never one the newest read placed.
    fn evict(&mut self, max_bands: usize) {
        let mut kept: usize = (self.chunks.values().flatten())
            .map(|tile| tile.bands.len())
            .sum();
        if kept <= max_bands {
            return;
        }
        let mut ages: Vec<(u64, i64)> = (self.chunks.iter())
            .flat_map(|(&chunk_ms, tiles)| tiles.iter().map(move |tile| (tile.read, chunk_ms)))
            .filter(|&(read, _)| read < self.reads)
            .collect();
        ages.sort_unstable();
        for (read, chunk_ms) in ages {
            if kept <= max_bands {
                break;
            }
            if let Some(tiles) = self.chunks.get_mut(&chunk_ms) {
                // One read places one tile of a chunk.
                tiles.retain(|tile| {
                    let stays = tile.read != read;
                    kept -= if stays { 0 } else { tile.bands.len() };
                    stays
                });
            }
        }
        self.chunks.retain(|_, tiles| !tiles.is_empty());
    }
}

/// The start of the chunk `time_ms` lies in.
fn chunk_of(time_ms: i64) -> i64 {
    time_ms.div_euclid(CHUNK_MS) * CHUNK_MS
}

/// `[from_ms, to_ms)` cut at the chunks' edges; empty when it is.
fn split(from_ms: i64, to_ms: i64) -> impl Iterator<Item = (i64, i64)> {
    let mut at_ms = from_ms;
    std::iter::from_fn(move || {
        let stretch = (at_ms < to_ms).then(|| (at_ms, (chunk_of(at_ms) + CHUNK_MS).min(to_ms)))?;
        at_ms = stretch.1;
        Some(stretch)
    })
}

/// The tile of the chunk opening at `chunk_ms`, swept over `band`.
fn build(
    cut: &ChunkCut<'_>,
    chunk_ms: i64,
    (band, colour): ((Decimal, Decimal), ColourKey),
) -> Tile {
    let end_ms = chunk_ms + CHUNK_MS;
    let window = GroupingWindow {
        start_ms: chunk_ms,
        end_ms,
        open_run_end_ms: end_ms,
        price_low: band.0,
        price_high: band.1,
    };
    let runs = sweep(cut.history, cut.grouping, window);
    let offset = |time_ms: i64| u16::try_from(time_ms - chunk_ms).unwrap_or(u16::MAX);
    let bands: Vec<Band> = runs
        .into_iter()
        .filter(|run| run.end_ms > run.start_ms)
        .map(|run| {
            let draft = run_draft(&run, (0.0, 0.0), (0.0, 0.0));
            let cell = coloured(draft, cut.heat_key(), cut.config());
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
        colour,
        bands,
        ranked,
        read: 0,
    }
}

/// Place `tile`'s bands into `cells`, in the sweep's order: of those on the
/// window's rows the `cap` strongest, cut to the window at `x`. Returns how
/// many the cap left out.
fn place(
    tile: &Tile,
    (chunk_ms, from_ms): (i64, i64),
    x: &impl Fn(i64) -> f64,
    rows: &mut PriceRows,
    cap: usize,
    cells: &mut Vec<(Order, HeatmapCell)>,
) -> usize {
    let on_rows: Vec<Option<(f64, f64)>> = (tile.bands.iter())
        .map(|band| rows.get(band.price_bucket))
        .collect();
    let shown = on_rows.iter().flatten().count();
    let mut kept = vec![shown <= cap; tile.bands.len()];
    if shown > cap {
        let strongest = tile.ranked.iter().map(|&index| index as usize);
        for index in strongest
            .filter(|&index| on_rows[index].is_some())
            .take(cap)
        {
            kept[index] = true;
        }
    }
    let bands = tile.bands.iter().zip(on_rows).zip(kept);
    cells.extend(bands.filter_map(|((band, row), kept)| {
        let (y0, y1) = row.filter(|_| kept)?;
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
    }));
    shown.saturating_sub(cap)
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

/// The runs [`sweep_grouped_runs`] draws over `window`, read at once.
fn sweep(
    history: &LiquidityHistory,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
) -> Vec<VisualLiquidityRun> {
    // A level nobody changed still stands in a stretch the book has not
    // reached, which the history's query ends at the book's last stamp.
    let ahead = (history.latest_book_ms()).is_some_and(|book_ms| book_ms <= window.start_ms);
    let standing = ahead.then(|| history.open_runs()).into_iter().flatten();
    sweep_grouped_runs(
        (history.runs_intersecting(window.start_ms, window.end_ms)).chain(standing),
        std::iter::empty::<&CoverageSegment>(),
        grouping,
        window,
    )
    .runs
}

#[cfg(test)]
#[path = "chunk_tiles_tests.rs"]
mod tests;
