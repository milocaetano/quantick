//! The book beside a held tape, placed from the sealed chunks the live lane
//! draws ([`crate::projection::lane_heat::chunk_tiles`]).
//!
//! Contract: over the same window, rows and grouping a held tape shows the
//! bands the live lane drew there, colour for colour: both read one store.
//! A read builds only chunks no earlier read built, so a drag back over
//! what was read, or a new end, builds none. Stretches with no recorded
//! book are labelled gaps.

use crate::LiquidityHistory;
use crate::grouping::EffectiveGrouping;
use crate::projection::heat_cells::{DraftCell, PriceRows, book_gaps, coloured};
use crate::projection::lane_heat::chunk_tiles::{ChunkCut, ChunkTiles, Order, order_of};
use crate::projection::model::{HISTORY_EVICTED, HeatmapCell, PriceWindow};
use crate::projection::past_heat::{PastHeat, reason_gap};

/// The book over `[blocks.0, blocks.1)` and `lead`'s milliseconds a side
/// ([`PastHeat::lead_ms`]), for a tape showing `window_ms`, out of `tiles`.
pub(crate) fn read_book(
    history: &LiquidityHistory,
    tiles: &mut ChunkTiles,
    blocks: (i64, i64),
    (lead_ms, lead_capped): (i64, bool),
    window_ms: i64,
    (prices, grouping): (PriceWindow, EffectiveGrouping),
) -> PastHeat {
    let lead_ms = lead_ms.max(0);
    let (from_ms, until_ms) = (
        blocks.0.saturating_sub(lead_ms),
        blocks.1.saturating_add(lead_ms),
    );
    let mut heat = PastHeat::empty(from_ms, until_ms, prices, grouping);
    (heat.lead_ms, heat.lead_capped) = (lead_ms, lead_capped);
    heat.bbo_lines = crate::projection::past_bbo_lines(history, from_ms, until_ms);
    let config = history.config();
    if !config.lane_depth_drawn() || until_ms <= from_ms {
        return heat;
    }
    // A held tape near NOW re-reads its trail as the book arrives
    // ([`PastHeat::fits`]).
    let newest_ms = history.latest_book_ms();
    heat.recorded_until_ms = newest_ms.map_or(from_ms, |latest| latest.clamp(from_ms, until_ms));
    let span_ms = (until_ms - from_ms) as f64;
    let fraction = |time_ms: i64| (time_ms.clamp(from_ms, until_ms) - from_ms) as f64 / span_ms;
    let cut = ChunkCut::new(
        history,
        (grouping, prices),
        window_ms,
        (from_ms, until_ms),
        newest_ms.unwrap_or(until_ms),
    );
    let mut rows = PriceRows::new(grouping, prices);
    let read = tiles.read(&cut, &mut rows, fraction);
    let mut bands: Vec<(Order, HeatmapCell)> = read.cells;
    bands.extend(read.fresh.into_iter().filter_map(|run| {
        let (y0, y1) = rows.get(run.price_bucket)?;
        let (x0, x1) = (fraction(run.start_ms), fraction(run.end_ms));
        let draft = DraftCell {
            generation: run.generation,
            side: run.side,
            price_bucket: run.price_bucket,
            quantity: run.quantity,
            peak: run.peak,
            x0,
            x1,
            y0,
            y1,
            at_ms: run.since_ms,
            carried: false,
            time_averaged: false,
            current_book: false,
            lead_span: None,
        };
        let cell = coloured(draft, cut.heat_key(), config);
        (x1 > x0).then(|| (order_of(&run), cell))
    }));
    bands.sort_unstable_by_key(|(order, _)| *order);
    heat.cells = bands.into_iter().map(|(_, cell)| cell).collect();
    if config.show_gaps {
        heat.gaps = book_gaps(history, from_ms, until_ms, |time_ms| {
            Some(fraction(time_ms))
        });
        if let Some(retained) = history
            .retention_start_ms()
            .filter(|&retained| retained > from_ms)
            && !heat
                .gaps
                .iter()
                .any(|gap| gap.precedes_capture() && gap.x1 >= fraction(retained))
        {
            heat.gaps
                .push(reason_gap(0.0, fraction(retained), HISTORY_EVICTED));
        }
    }
    heat
}
