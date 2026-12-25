//! The strip that previews the current book after the last candle: each row
//! has the colour of the lane's band beside it and the book's exact size.
use super::*;
use crate::history::RestingSide;
use std::collections::BTreeMap;

const BIDS: [(i64, i64); 4] = [(95, 50), (94, 20), (93, 5), (92, 300)];
const ASKS: [(i64, i64); 3] = [(108, 40), (109, 10), (110, 120)];

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

/// [`engine`] with a deeper book and the strip switched on, cut to
/// `max_visible_cells`.
fn previewing(max_visible_cells: usize) -> BookEngine {
    previewing_with(max_visible_cells, false)
}

/// [`previewing`], its lane's depth averaged over time or not.
fn previewing_with(max_visible_cells: usize, averaging: bool) -> BookEngine {
    let mut config = config();
    config.live_lane.forward_book_preview = true;
    config.live_lane.depth_time_averaging = averaging;
    config.max_visible_cells = max_visible_cells;
    let mut engine = BookEngine::new("WINV26");
    engine.set_enabled(true, GENERATION);
    engine.apply_visual_config(config);
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        observed_at_ms: 999,
        effective_at_ms: 999,
        price_step: Some(Decimal::ONE),
        snapshot: BookSnapshot::new(
            10,
            BIDS.iter()
                .map(|&(price, size)| level(price, size))
                .collect(),
            ASKS.iter()
                .map(|&(price, size)| level(price, size))
                .collect(),
            BookCoverage::Limited {
                levels_per_side: 10,
            },
        ),
    });
    engine.record_trade(&print());
    engine
}

/// The bid at `price` now rests `quantity`, stamped `book_ms`.
fn rest(engine: &mut BookEngine, update_id: u64, book_ms: i64, price: i64, quantity: i64) {
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "WINV26".to_owned(),
        generation: GENERATION,
        event_time_ms: book_ms,
        delta: BookDelta::new(
            update_id,
            update_id,
            vec![level(price, quantity)],
            Vec::new(),
        ),
    });
}

type Row = (bool, Decimal);
type Shade = (Decimal, f32, f32);

fn row(cell: &HeatmapCell) -> Row {
    (matches!(cell.side, RestingSide::Bid), cell.price_bucket)
}

/// The strip's rows of the frame at `now_ms`, and the lane's newest band of
/// each row: quantity, intensity and alpha.
fn frame(engine: &mut BookEngine, now_ms: i64) -> (BTreeMap<Row, Shade>, BTreeMap<Row, Shade>) {
    let visible = (engine.project(&request(now_ms), SettledAge::Due)).expect("the tape projects");
    let mut strip = BTreeMap::new();
    let mut newest: BTreeMap<Row, (f64, Shade)> = BTreeMap::new();
    for cell in visible.projection.cells.iter() {
        let shade = (cell.quantity, cell.intensity, cell.alpha);
        if cell.current_book {
            strip.insert(row(cell), shade);
        } else if !cell.carried && newest.get(&row(cell)).is_none_or(|held| cell.x1 >= held.0) {
            newest.insert(row(cell), (cell.x1, shade));
        }
    }
    let newest = newest
        .into_iter()
        .map(|(row, band)| (row, band.1))
        .collect();
    (strip, newest)
}

/// The trader's frame: the strip brighter and bluer than the heat on both
/// sides of it. A row was ranked on the scale in force at the book's last
/// update, the band beside it on the scale in force when its size last
/// changed.
#[test]
fn a_strip_row_has_the_colour_of_the_band_beside_it() {
    let mut engine = previewing(10_000);
    // The book grows tenfold around levels that rest: the scale steps, the
    // resting levels keep the colour they began with.
    for (step, update_id) in (0..40_i64).zip((11_u64..).step_by(2)) {
        let book_ms = 2_000 + step * 2_000;
        rest(
            &mut engine,
            update_id,
            book_ms,
            96 + step % 5,
            2_000 + step * 100,
        );
        // The new run has stood for 10 ms when the frame reads it.
        confirm(&mut engine, update_id + 1, book_ms + 10);
        let (strip, newest) = frame(&mut engine, book_ms + 20);
        assert!(
            strip.len() > BIDS.len() + ASKS.len(),
            "step {step}: {strip:?}"
        );
        for (row, (_, intensity, alpha)) in &strip {
            let Some((_, beside, beside_alpha)) = newest.get(row) else {
                continue;
            };
            assert_eq!(
                (intensity, alpha),
                (beside, beside_alpha),
                "step {step}, row {row:?}: the strip and the band beside it differ"
            );
        }
        assert!(
            newest.len() >= BIDS.len(),
            "step {step}: the lane draws the resting levels"
        );
    }
}

/// A level breathing by a few lots inside its run: the row's colour holds
/// still, as the band's does, while its quantity is the book's exact size.
#[test]
fn a_breathing_level_keeps_its_colour_and_reads_its_exact_size() {
    let mut engine = previewing(10_000);
    let bid = (true, Decimal::from(95));
    let (before, _) = frame(&mut engine, 1_100);
    assert_eq!(before[&bid].0, Decimal::from(50));
    let steps = (11_u64..).zip([1_140, 1_180, 1_220, 1_260]);
    for ((update_id, book_ms), quantity) in steps.zip([52, 48, 54, 51]) {
        rest(&mut engine, update_id, book_ms, 95, quantity);
        let (strip, newest) = frame(&mut engine, book_ms + 10);
        assert_eq!(strip[&bid].0, Decimal::from(quantity), "the exact book");
        assert_eq!(
            (strip[&bid].1, strip[&bid].2),
            (before[&bid].1, before[&bid].2),
            "{quantity} lots is inside the run that opened at 50"
        );
        assert_eq!(
            (strip[&bid].1, strip[&bid].2),
            (newest[&bid].1, newest[&bid].2)
        );
        for (other, shade) in &strip {
            if *other != bid {
                assert_eq!(shade, &before[other], "row {other:?} did not change");
            }
        }
    }
}

/// A level drifting in steps under 10%: the run the row is coloured by is
/// cut again before the book is more than 10% from it, so the colour never
/// lags the true size by more.
#[test]
fn a_slow_drift_never_leaves_the_colour_over_a_tenth_behind() {
    let mut engine = previewing(10_000);
    let mut quantity = 50_i64;
    for (step, update_id) in (0..30_i64).zip(11_u64..) {
        quantity += (quantity / 25).max(1);
        rest(&mut engine, update_id, 1_100 + step * 40, 95, quantity);
        let drawn = (engine.history.open_runs())
            .find(|run| run.side == RestingSide::Bid && run.price_bucket == Decimal::from(95))
            .expect("the level's open run")
            .quantity;
        let exact = Decimal::from(quantity);
        assert!(
            (exact - drawn).abs() * Decimal::from(10) <= exact.max(drawn),
            "step {step}: drawn from {drawn}, the book holds {exact}"
        );
    }
}

/// The lane's bands never take a strip row's place under the cell cap.
#[test]
fn the_cell_cap_drops_no_strip_row() {
    // The history holds four times the visual cap: eight cells for seven rows.
    let mut engine = previewing(2);
    // One level changing every 10 ms: more bands in the window than the room left.
    for (step, update_id) in (0..25_i64).zip(11_u64..) {
        let quantity = if step % 2 == 0 { 900 } else { 400 };
        rest(&mut engine, update_id, 1_100 + step * 10, 94, quantity);
    }
    let (strip, _) = frame(&mut engine, 1_360);
    assert_eq!(
        strip.len(),
        BIDS.len() + ASKS.len(),
        "every row of the book: {strip:?}"
    );
}

/// The whole strip went dark about twice a minute on a live feed: a book
/// with no update for half a second lost its rows. A lull is no stop: the
/// last known book keeps every row and its colour. Averaged, its rows fill
/// the lane from the last update to the edge; else they claim no lane time.
#[test]
fn a_lull_keeps_every_row_of_the_last_known_book() {
    for averaging in [false, true] {
        let mut engine = previewing_with(10_000, averaging);
        let (before, _) = frame(&mut engine, 1_100);
        assert_eq!(
            before.len(),
            BIDS.len() + ASKS.len(),
            "averaging {averaging}"
        );
        for now_ms in [1_600, 3_000, 9_000] {
            let visible = (engine.project(&request(now_ms), SettledAge::Due)).expect("a frame");
            let rows: Vec<_> = (visible.projection.cells.iter())
                .filter(|cell| cell.current_book)
                .collect();
            assert!(
                rows.iter().all(|cell| (cell.x1 > cell.x0) == averaging),
                "averaging {averaging}, {now_ms}: only an averaged lane is filled by these rows"
            );
            let (strip, _) = frame(&mut engine, now_ms);
            assert_eq!(strip, before, "averaging {averaging}, {now_ms}");
        }
    }
}
