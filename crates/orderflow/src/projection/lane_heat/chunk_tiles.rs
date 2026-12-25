//! The recorded book, sealed in fixed market-time chunks: the one reader of
//! the exact live lane and of a tape held in the past.
//!
//! Contract: market time is cut into [`CHUNK_MS`] chunks aligned to zero. A
//! chunk is sealed once the book has passed its end: its runs are final
//! there. It is swept once into a tile over a price band around the window,
//! each band coloured on the scale in force when it began, never on what
//! the window shows, and kept under the chunk's span, the grouping, the
//! band and what colour reads ([`ColourKey`]). Retention truncating the
//! history behind a sealed chunk never recolours it while its tile is kept.
//! A read places the sealed chunks its window touches from their tiles; only the open chunk, and a
//! stretch the history's floor cuts, are swept fresh. Every chunk, sealed or
//! fresh, draws at most [`ChunkCut::tile_cap`] bands on the window's rows.
//! Past that it is drawn coarser in time, never with a row left out while the
//! share holds a band a row: cut into equal columns, each row shows its
//! strongest run in each, from the row's first run there to its last, holes
//! between them included ([`Columns`]). At the book's newest edge a row shows
//! the run that stands, never a stronger one that ended ([`stand_at_edge`]);
//! once that column closes it is drawn as the others. The columns start as
//! long as the tape's span asks ([`Fineness::starting`]) and never get
//! shorter by themselves: only a chunk past its share as it fills makes them
//! longer. A sealed chunk keeps each row as it first drew it ([`Lengths`]),
//! whatever the price rows, the book after it or the retention floor do; only
//! where new price rows leave no room for that is it cut coarser, never left
//! bare. So sealing a chunk or sliding the window changes no closed column,
//! and the book alone recolours at most the open chunk. The same window reads
//! the same bands live or held, a pan builds only the chunks no read built
//! before, and a vertical pan inside the band builds none.
//! Tiles are a cache of at most [`MAX_KEPT_BANDS`], least recently read out
//! first, so a price zoom left behind goes before time still read: the
//! history's runs stay the store, and a tile read again after it went is built
//! from them, on the scale they still hold. Owner: the live lane
//! (`lane_heat`), which lends it to the held book (`tape/held/past_book.rs`).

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

/// The most columns a chunk past its share is cut into, a power of two.
const FINEST: usize = 64;

/// How finely a chunk is drawn: its columns of time, or every run as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Fineness(usize);

impl Fineness {
    const EXACT: Self = Self(usize::MAX);

    /// The finest a tape of `window_ms` is drawn: [`COLUMNS_SHOWN`] columns
    /// across it, never shorter; every run as it was on a short tape.
    fn starting(window_ms: i64) -> Self {
        if window_ms < MERGED_FROM_MS {
            return Self::EXACT;
        }
        let columns = usize::try_from(CHUNK_MS * COLUMNS_SHOWN / window_ms).unwrap_or(1);
        Self(1 << columns.max(1).ilog2())
    }
}

/// The columns a long tape shows at most: what a full-depth BTC book fits its
/// share in at 30 min, so that such a book keeps one length from the start.
const COLUMNS_SHOWN: i64 = 128;
/// The span from which a tape starts merged; a shorter one starts exact.
const MERGED_FROM_MS: i64 = 300_000;

/// A run inside its chunk, as the cut into columns reads it; `from` and `to`
/// are milliseconds after the chunk's start.
#[derive(Clone)]
struct Piece {
    /// Its bucket, side (ask) and generation: a cut never joins two.
    row: (Decimal, bool, u64),
    quantity: Decimal,
    from: u16,
    to: u16,
}

/// The piece `index` drawn over `from..to`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stretch {
    index: usize,
    from: u16,
    to: u16,
}

/// A chunk's pieces cut into equal columns of time: what each row shows in
/// each column, `None` where nothing of it rested.
struct Columns {
    rows: Vec<[Option<Stretch>; FINEST]>,
    count: usize,
}

impl Columns {
    /// `pieces` cut into `count` columns, a power of two up to [`FINEST`]:
    /// the same as a finer cut halved to it.
    fn of(pieces: &[Piece], count: usize) -> Self {
        let opens = |column: usize| offset_ms(column as i64 * CHUNK_MS / count as i64);
        let holds = |at: u16| ((usize::from(at) + 1) * count - 1) / CHUNK_MS as usize;
        let mut slots: BTreeMap<(Decimal, bool, u64), usize> = BTreeMap::new();
        let mut rows = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            let slot = *slots.entry(piece.row).or_insert_with(|| {
                rows.push([None; FINEST]);
                rows.len() - 1
            });
            let (first, last) = (holds(piece.from), holds(piece.to - 1));
            for (held, column) in rows[slot][first..=last].iter_mut().zip(first..) {
                let stretch = Stretch {
                    index,
                    from: piece.from.max(opens(column)),
                    to: piece.to.min(opens(column + 1)),
                };
                *held = stronger(pieces, *held, Some(stretch));
            }
        }
        Self { rows, count }
    }

    /// Half as many columns, each twice as long.
    fn halve(&mut self, pieces: &[Piece]) {
        self.count /= 2;
        for row in &mut self.rows {
            for column in 0..self.count {
                row[column] = stronger(pieces, row[2 * column], row[2 * column + 1]);
            }
        }
    }

    /// How many bands [`Self::stretches`] draws.
    fn bands(&self) -> usize {
        let of = |row: &[Option<Stretch>]| {
            let mut last = None;
            (row.iter().flatten())
                .filter(|stretch| last.replace(stretch.index) != Some(stretch.index))
                .count()
        };
        self.rows.iter().map(|row| of(&row[..self.count])).sum()
    }

    /// The bands drawn: neighbouring columns showing one run are one band.
    fn stretches(&self) -> Vec<Stretch> {
        let mut stretches: Vec<Stretch> = Vec::new();
        for row in &self.rows {
            for stretch in row[..self.count].iter().flatten() {
                match stretches.last_mut() {
                    Some(last) if last.index == stretch.index => last.to = stretch.to,
                    _ => stretches.push(*stretch),
                }
            }
        }
        stretches
    }
}

/// What one row shows over two stretches of it together: the run of the
/// largest quantity, the earlier of equal ones, over all both cover.
fn stronger(pieces: &[Piece], a: Option<Stretch>, b: Option<Stretch>) -> Option<Stretch> {
    let (Some(first), Some(second)) = (a, b) else {
        return a.or(b);
    };
    let strength = |index: usize| (pieces[index].quantity, Reverse(pieces[index].from));
    let strongest = if strength(second.index) > strength(first.index) {
        second
    } else {
        first
    };
    Some(Stretch {
        index: strongest.index,
        from: first.from.min(second.from),
        to: first.to.max(second.to),
    })
}

/// How finely `pieces` fit `cap` bands, no finer than `limit`, and what is
/// drawn of them: `None` when each is, as it was. More than `cap` bands only
/// when the chunk shows more rows than that.
fn cut_to_fit(pieces: &[Piece], cap: usize, limit: Fineness) -> (Fineness, Option<Vec<Stretch>>) {
    if limit == Fineness::EXACT && pieces.len() <= cap {
        return (Fineness::EXACT, None);
    }
    let mut columns = Columns::of(pieces, limit.0.min(FINEST));
    while columns.count > 1 && columns.bands() > cap {
        columns.halve(pieces);
    }
    (Fineness(columns.count), Some(columns.stretches()))
}

/// Rows a sealed chunk was drawn on, and how finely.
#[derive(Debug, Clone, Copy)]
struct DrawnRows {
    low: Decimal,
    high: Decimal,
    columns: Fineness,
}

impl DrawnRows {
    fn of(pieces: &[Piece], columns: Fineness) -> Option<Self> {
        let rows = || pieces.iter().map(|piece| piece.row.0);
        Some(Self {
            low: rows().min()?,
            high: rows().max()?,
            columns,
        })
    }
}

/// What is drawn of a chunk's pieces, `None` as in [`cut_to_fit`], and the
/// longest column of it that merged ([`merged_ms`]).
type Cut = (Option<Vec<Stretch>>, Option<i64>);

/// `pieces` of a chunk drawn before, each row as finely as it was first
/// (`drawn`), the rows no read drew yet in what that leaves of `cap`; and
/// those rows. `None` past `cap`: the chunk is then cut whole.
fn cut_as_drawn(
    pieces: &[Piece],
    cap: usize,
    drawn: &[DrawnRows],
    limit: Fineness,
) -> Option<(Cut, Option<DrawnRows>)> {
    let mut groups: Vec<(Vec<Piece>, Vec<usize>)> = vec![Default::default(); drawn.len() + 1];
    for (index, piece) in pieces.iter().enumerate() {
        let on = |rows: &DrawnRows| (rows.low..=rows.high).contains(&piece.row.0);
        let group = &mut groups[drawn.iter().position(on).unwrap_or(drawn.len())];
        group.0.push(piece.clone());
        group.1.push(index);
    }
    let mut all: Vec<Stretch> = Vec::new();
    let mut column_ms: Option<i64> = None;
    let mut first = None;
    for (at, (group, places)) in groups.iter().enumerate() {
        let rows = drawn.get(at);
        let left = cap.saturating_sub(all.len());
        let (share, limit) = rows.map_or((left, limit), |rows| (usize::MAX, rows.columns));
        let (columns, stretches) = cut_to_fit(group, share, limit);
        if rows.is_none() {
            first = DrawnRows::of(group, columns);
        }
        if let Some(stretches) = stretches {
            column_ms = column_ms.max(merged_ms(group, &stretches, columns));
            all.extend(stretches.into_iter().map(|stretch| Stretch {
                index: places[stretch.index],
                ..stretch
            }));
        } else {
            all.extend(group.iter().zip(places).map(|(piece, &index)| Stretch {
                index,
                from: piece.from,
                to: piece.to,
            }));
        }
    }
    let as_it_was = column_ms.is_none() && all.len() == pieces.len();
    (all.len() <= cap).then_some((((!as_it_was).then_some(all), column_ms), first))
}

/// How long the columns are that `stretches` merged `pieces` in; `None` when
/// they draw each piece as it was.
fn merged_ms(pieces: &[Piece], stretches: &[Stretch], columns: Fineness) -> Option<i64> {
    let as_it_was = |stretch: &Stretch| {
        let piece = &pieces[stretch.index];
        (piece.from, piece.to) == (stretch.from, stretch.to)
    };
    let merged = stretches.len() != pieces.len() || !stretches.iter().all(as_it_was);
    merged.then(|| CHUNK_MS / i64::try_from(columns.0).unwrap_or(i64::MAX))
}

/// End each of `stretches` that reaches `edge`, where the book stands now,
/// where the row's run standing there begins, and draw that run from there:
/// at most one band more a row, past the chunk's share. The window's shares
/// left free ([`ChunkCut::tile_cap`]) hold them unless they are nearly full.
fn stand_at_edge(pieces: &[Piece], stretches: &mut Vec<Stretch>, edge: u16) {
    let standing: BTreeMap<(Decimal, bool, u64), usize> = (pieces.iter().enumerate())
        .filter(|(_, piece)| piece.to == edge)
        .map(|(index, piece)| (piece.row, index))
        .collect();
    for at in 0..stretches.len() {
        let Stretch { index, to, .. } = stretches[at];
        if to != edge || pieces[index].to == edge {
            continue;
        }
        if let Some(&stands) = standing.get(&pieces[index].row) {
            let from = pieces[stands].from;
            stretches[at].to = from;
            stretches.push(Stretch {
                index: stands,
                from,
                to: edge,
            });
        }
    }
}

/// Keep `cap` of `bands`, the rows nearest the middle of `prices` first: the
/// prices read reach past the screen on both sides, centred on it when they
/// were last read.
fn keep_middle<T>(
    bands: &mut Vec<T>,
    cap: usize,
    prices: PriceWindow,
    price_bucket: impl Fn(&T) -> Decimal,
) {
    if bands.len() <= cap {
        return;
    }
    let middle = (prices.low + prices.high) / Decimal::TWO;
    let mut order: Vec<usize> = (0..bands.len()).collect();
    order.sort_by_key(|&index| (price_bucket(&bands[index]) - middle).abs());
    let mut kept = vec![false; bands.len()];
    for &index in &order[..cap] {
        kept[index] = true;
    }
    let mut kept = kept.into_iter();
    bands.retain(|_| kept.next().unwrap_or(false));
}

/// Milliseconds after a chunk's start, which fit: a chunk is [`CHUNK_MS`].
fn offset_ms(ms: i64) -> u16 {
    u16::try_from(ms).unwrap_or(u16::MAX)
}

/// One sealed chunk's bands, in the sweep's order.
#[derive(Debug)]
struct Tile {
    grouping: EffectiveGrouping,
    /// The prices swept: a window inside them reads every row it shows.
    band: (Decimal, Decimal),
    colour: ColourKey,
    bands: Vec<Band>,
    /// What the last window drew of it.
    drawn: Option<Drawn>,
    /// The read that last placed it.
    read: u64,
}

/// What a window draws of a tile, kept while it asks the same.
#[derive(Debug)]
struct Drawn {
    /// The prices, the chunk's share and the lengths it was drawn under.
    asked: (PriceWindow, usize, u64),
    /// `None` when every band on the window's rows is drawn as it was.
    bands: Option<Vec<Band>>,
    /// [`merged_ms`].
    column_ms: Option<i64>,
    dropped: usize,
}

impl Tile {
    /// Approximate bytes this tile holds.
    #[cfg(test)]
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.held() * std::mem::size_of::<Band>()
    }

    /// The bands it holds, the drawn ones too.
    fn held(&self) -> usize {
        let drawn = self.drawn.as_ref().and_then(|drawn| drawn.bands.as_ref());
        self.bands.len() + drawn.map_or(0, Vec::len)
    }

    /// What `cut`'s window draws of it, the chunk opening at `chunk_ms`.
    fn draw(
        &mut self,
        cut: &ChunkCut<'_>,
        chunk_ms: i64,
        lengths: &mut Lengths,
        rows: &mut PriceRows,
    ) -> &Drawn {
        let cap = cut.tile_cap();
        let asked = (cut.prices, cap, lengths.began);
        let kept = self.drawn.take().filter(|drawn| drawn.asked == asked);
        let drawn = kept.unwrap_or_else(|| {
            let shown: Vec<Band> = (self.bands.iter())
                .filter(|band| rows.get(band.price_bucket).is_some())
                .copied()
                .collect();
            let pieces: Vec<Piece> = (shown.iter())
                .map(|band| Piece {
                    row: (
                        band.price_bucket,
                        band.side == RestingSide::Ask,
                        band.generation,
                    ),
                    quantity: band.quantity,
                    from: band.from,
                    to: band.to,
                })
                .collect();
            let (stretches, column_ms) = lengths.cut(chunk_ms, &pieces, cap);
            let mut dropped = 0;
            let bands = stretches.map(|stretches| {
                let mut bands: Vec<Band> = (stretches.into_iter())
                    .map(|Stretch { index, from, to }| Band {
                        from,
                        to,
                        ..shown[index]
                    })
                    .collect();
                keep_middle(&mut bands, cap, cut.prices, |band| band.price_bucket);
                dropped = shown.len().saturating_sub(bands.len());
                bands
            });
            Drawn {
                asked,
                bands,
                column_ms,
                dropped,
            }
        });
        self.drawn.insert(drawn)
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

    /// The runs of the stretch `[from_ms, to_ms)` of one chunk, swept fresh
    /// and cut as the chunk's tile is, into `read`.
    fn sweep_fresh(
        &self,
        (from_ms, to_ms): (i64, i64),
        lengths: &mut Lengths,
        rows: &mut PriceRows,
        read: &mut ChunkRead,
    ) {
        let window = GroupingWindow {
            start_ms: from_ms,
            end_ms: to_ms,
            open_run_end_ms: self.open_run_end_ms,
            price_low: self.prices.low,
            price_high: self.prices.high,
        };
        let mut runs = sweep(self.history, self.grouping, window);
        runs.retain(|run| run.end_ms > run.start_ms && rows.get(run.price_bucket).is_some());
        let chunk_ms = chunk_of(from_ms);
        let pieces: Vec<Piece> = (runs.iter())
            .map(|run| Piece {
                row: (
                    run.price_bucket,
                    run.side == RestingSide::Ask,
                    run.generation,
                ),
                quantity: run.quantity,
                from: offset_ms(run.start_ms - chunk_ms),
                to: offset_ms(run.end_ms - chunk_ms),
            })
            .collect();
        let cap = self.tile_cap();
        let (stretches, merged) = lengths.cut(chunk_ms, &pieces, cap);
        if let Some(mut stretches) = stretches {
            let swept = runs.len();
            read.column_ms = read.column_ms.max(merged);
            keep_middle(&mut stretches, cap, self.prices, |stretch| {
                pieces[stretch.index].row.0
            });
            // A chunk the book has not passed ends where the book stands, or
            // is carried past its end.
            if (self.history.latest_book_ms()).is_some_and(|book| chunk_of(book) <= chunk_ms) {
                let edge_ms = self.open_run_end_ms.min(chunk_ms + CHUNK_MS);
                stand_at_edge(&pieces, &mut stretches, offset_ms(edge_ms - chunk_ms));
            }
            runs = (stretches.into_iter())
                .map(|stretch| VisualLiquidityRun {
                    start_ms: chunk_ms + i64::from(stretch.from),
                    end_ms: chunk_ms + i64::from(stretch.to),
                    ..runs[stretch.index].clone()
                })
                .collect();
            read.dropped += swept.saturating_sub(runs.len());
        }
        for run in &mut runs {
            run.start_ms = run.start_ms.max(self.start_ms);
        }
        runs.retain(|run| run.end_ms > run.start_ms);
        read.fresh.extend(runs);
    }
}

/// How finely the chunks drawn are cut. What a sealed chunk was drawn with
/// stays, and no chunk after is cut finer, until the tape's span or cap moves
/// the chunks' share, or the rows are grouped again or zoomed past
/// [`Self::ZOOM`].
#[derive(Debug, Clone)]
struct Lengths {
    asked: (usize, Fineness, EffectiveGrouping),
    /// The height of the prices read when these began.
    height: Decimal,
    /// The read these began at, which no others did.
    began: u64,
    /// The rows each sealed chunk was drawn on, first drawn first.
    sealed: BTreeMap<i64, Vec<DrawnRows>>,
    coarsest: Fineness,
    newest_ms: i64,
    /// The chunk the book stands in.
    open_ms: i64,
}

impl Lengths {
    /// How far the prices read may grow or shrink, either way.
    const ZOOM: Decimal = Decimal::TWO;

    /// `held` while it answers for `cut`, else none yet, from `read` on.
    fn of(held: Option<Self>, cut: &ChunkCut<'_>, read: u64) -> Self {
        let starting = Fineness::starting(cut.window_ms);
        let asked = (cut.tile_cap(), starting, cut.grouping);
        let height = cut.prices.high - cut.prices.low;
        let mut lengths = held
            .filter(|held| {
                held.asked == asked
                    && height <= held.height * Self::ZOOM
                    && held.height <= height * Self::ZOOM
            })
            .unwrap_or(Self {
                asked,
                height,
                began: read,
                sealed: BTreeMap::new(),
                coarsest: starting,
                newest_ms: i64::MIN,
                open_ms: i64::MIN,
            });
        lengths.open_ms = (cut.history.latest_book_ms()).map_or(i64::MIN, chunk_of);
        lengths
    }

    /// `pieces` of the chunk opening at `chunk_ms`, cut to `cap` bands. A
    /// sealed chunk keeps every row as first drawn while they fit; past that
    /// it is cut whole, coarser rather than bare, until they fit again.
    fn cut(&mut self, chunk_ms: i64, pieces: &[Piece], cap: usize) -> Cut {
        if let Some(drawn) = self.sealed.get_mut(&chunk_ms) {
            if let Some((cut, first)) = cut_as_drawn(pieces, cap, drawn, self.coarsest) {
                drawn.extend(first);
                return cut;
            }
            let (columns, stretches) = cut_to_fit(pieces, cap, self.asked.1);
            let merged = (stretches.as_ref()).and_then(|cut| merged_ms(pieces, cut, columns));
            return (stretches, merged);
        }
        let (columns, stretches) = cut_to_fit(pieces, cap, self.coarsest);
        if chunk_ms < self.open_ms
            && let Some(rows) = DrawnRows::of(pieces, columns)
        {
            self.sealed.insert(chunk_ms, vec![rows]);
        }
        // Not one the book has not reached: it would hide the open one.
        if (self.newest_ms..=self.open_ms).contains(&chunk_ms) {
            self.newest_ms = chunk_ms;
            self.coarsest = self.coarsest.min(columns);
        }
        let merged = (stretches.as_ref()).and_then(|cut| merged_ms(pieces, cut, columns));
        (stretches, merged)
    }
}

/// What a tile is built on besides its chunk and grouping.
struct TileAsk {
    band: (Decimal, Decimal),
    colour: ColourKey,
}

/// What a read placed: the sealed chunks' bands, and the rest of the
/// window's runs, swept fresh.
#[derive(Debug, Default)]
pub(in crate::projection) struct ChunkRead {
    /// The placed bands, each with its run's place in the sweep's order.
    pub(in crate::projection) cells: Vec<(Order, HeatmapCell)>,
    pub(in crate::projection) fresh: Vec<VisualLiquidityRun>,
    /// Bands the chunks' share saved: the runs swept less the bands drawn.
    pub(in crate::projection) dropped: usize,
    /// The longest column any chunk's runs were merged in
    /// ([`HeatmapProjection::heat_column_ms`](crate::projection::HeatmapProjection::heat_column_ms)).
    pub(in crate::projection) column_ms: Option<i64>,
}

/// The sealed chunks, by chunk start.
#[derive(Debug, Default)]
pub(crate) struct ChunkTiles {
    /// The grouping and prices new tiles are swept over: the window's, and
    /// as much again above and below, kept while the window stays inside.
    band: Option<(EffectiveGrouping, Decimal, Decimal)>,
    /// Each chunk's tiles, newest first.
    chunks: BTreeMap<i64, Vec<Tile>>,
    lengths: Option<Lengths>,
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

    /// Take over what `other` drew its chunks with, but none of its tiles.
    #[cfg(test)]
    pub(crate) fn keep_lengths_of(&mut self, other: &Self) {
        self.lengths.clone_from(&other.lengths);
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
        // the cut reads what the chunk holds.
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
        let ask = TileAsk {
            band: self.band(cut),
            colour: ColourKey::of(
                history,
                CacheEpoch::of(history, &settled_settings(cut.config())),
            ),
        };
        let mut lengths = Lengths::of(self.lengths.take(), cut, self.reads);
        if let Some(floor) = floor {
            (lengths.sealed).retain(|&chunk_ms, _| chunk_ms >= chunk_of(floor));
        }
        for stretch in split(opens_ms, first) {
            cut.sweep_fresh(stretch, &mut lengths, rows, &mut read);
        }
        for chunk_ms in (first..last).step_by(CHUNK_MS as usize) {
            let tile = self.tile(cut, chunk_ms, &ask);
            let drawn = tile.draw(cut, chunk_ms, &mut lengths, rows);
            read.dropped += drawn.dropped;
            read.column_ms = read.column_ms.max(drawn.column_ms);
            let drawn = tile.drawn.as_ref().and_then(|drawn| drawn.bands.as_ref());
            let bands = drawn.unwrap_or(&tile.bands);
            place(bands, (chunk_ms, cut.start_ms), &x, rows, &mut read.cells);
        }
        // After the sealed ones, whose length it takes over.
        for stretch in split(last, ends_ms) {
            cut.sweep_fresh(stretch, &mut lengths, rows, &mut read);
        }
        self.lengths = Some(lengths);
        // The cut at the window's start moved runs in the order.
        read.fresh.sort_by_key(order_of);
        self.evict(MAX_KEPT_BANDS);
        read
    }

    /// The sealed chunk opening at `chunk_ms`, built if no tile fits `cut`.
    fn tile(&mut self, cut: &ChunkCut<'_>, chunk_ms: i64, ask: &TileAsk) -> &mut Tile {
        let tiles = self.chunks.entry(chunk_ms).or_default();
        let found = tiles.iter().position(|tile| {
            tile.grouping == cut.grouping
                && tile.colour == ask.colour
                && tile.band.0 <= cut.prices.low
                && cut.prices.high <= tile.band.1
        });
        let mut tile = match found {
            Some(index) => tiles.remove(index),
            None => {
                self.built += 1;
                build(cut, chunk_ms, ask)
            }
        };
        tile.read = self.reads;
        tiles.insert(0, tile);
        tiles.truncate(TILES_PER_CHUNK);
        &mut tiles[0]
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

    /// Keep the tiles the last read placed, and no other.
    pub(crate) fn keep_last_read(&mut self) {
        self.evict(0);
    }

    /// Drop the tiles least recently read until at most `max_bands` bands
    /// are kept; never one the newest read placed.
    fn evict(&mut self, max_bands: usize) {
        let mut kept: usize = (self.chunks.values().flatten()).map(Tile::held).sum();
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
                    kept -= if stays { 0 } else { tile.held() };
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
fn build(cut: &ChunkCut<'_>, chunk_ms: i64, &TileAsk { band, colour }: &TileAsk) -> Tile {
    let end_ms = chunk_ms + CHUNK_MS;
    let window = GroupingWindow {
        start_ms: chunk_ms,
        end_ms,
        open_run_end_ms: end_ms,
        price_low: band.0,
        price_high: band.1,
    };
    let runs = sweep(cut.history, cut.grouping, window);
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
                from: offset_ms(run.start_ms - chunk_ms),
                to: offset_ms(run.end_ms - chunk_ms),
                side: run.side,
                intensity: cell.intensity,
                alpha: cell.alpha,
            }
        })
        .collect();
    Tile {
        grouping: cut.grouping,
        band,
        colour,
        bands,
        drawn: None,
        read: 0,
    }
}

/// Place `bands` of the chunk opening at `chunk_ms` into `cells`, those on
/// the window's rows, cut to the window at `x`.
fn place(
    bands: &[Band],
    (chunk_ms, from_ms): (i64, i64),
    x: &impl Fn(i64) -> f64,
    rows: &mut PriceRows,
    cells: &mut Vec<(Order, HeatmapCell)>,
) {
    cells.extend(bands.iter().filter_map(|band| {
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
    }));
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
#[path = "chunk_length_tests.rs"]
mod length_tests;
#[cfg(test)]
#[path = "chunk_tiles_tests.rs"]
mod tests;
