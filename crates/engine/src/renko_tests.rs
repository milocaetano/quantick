use super::*;
use crate::Side;

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1_000 + agg_id as i64 * 100,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// Every brick `prices` close, on a 1-point step with 3-tick bricks
/// (2 points tall).
fn bricks(prices: &[i64]) -> (RenkoBarBuilder, Vec<Bar>) {
    let mut builder = RenkoBarBuilder::with_step(3, Decimal::ONE);
    let mut closed = Vec::new();
    for (i, price) in prices.iter().enumerate() {
        builder.push_into(&print(i as u64, *price), &mut closed);
    }
    (builder, closed)
}

fn levels(bar: &Bar) -> (Decimal, Decimal) {
    (bar.open, bar.close)
}

#[test]
fn a_fresh_builder_breaking_down_first_closes_the_cell_downward() {
    // 10 sits in [10, 12]; 9 is a step under its bottom.
    let (_, closed) = bricks(&[10, 9]);
    assert_eq!(closed.len(), 1);
    assert_eq!(levels(&closed[0]), (Decimal::from(12), Decimal::from(10)));
    assert_eq!(closed[0].high, Decimal::from(12), "the body is a wick too");
}

#[test]
fn a_touch_of_the_level_is_not_a_break() {
    // Up 10->12 on 13; 14 touches the next level, 15 trades past it.
    let (_, touched) = bricks(&[10, 13, 14]);
    assert_eq!(touched.len(), 1);
    let (_, broken) = bricks(&[10, 13, 14, 15]);
    assert_eq!(broken.len(), 2);
    assert_eq!(levels(&broken[1]), (Decimal::from(12), Decimal::from(14)));
}

#[test]
fn a_reversal_needs_two_bricks_and_a_step() {
    // After up 10->12, down needs 12 - 4 - 1 = 7: 8 is not enough.
    let (_, held) = bricks(&[10, 13, 8]);
    assert_eq!(held.len(), 1);
    let (_, reversed) = bricks(&[10, 13, 7]);
    assert_eq!(reversed.len(), 2);
    assert_eq!(levels(&reversed[1]), (Decimal::from(10), Decimal::from(8)));
}

#[test]
fn push_reports_a_single_close() {
    let mut builder = RenkoBarBuilder::with_step(3, Decimal::ONE);
    assert!(builder.push(&print(0, 10)).is_none());
    let brick = builder.push(&print(1, 13)).expect("13 breaks the cell");
    assert_eq!(levels(&brick), (Decimal::from(10), Decimal::from(12)));
}

#[test]
#[should_panic(expected = "call push_into")]
fn push_refuses_a_print_that_closes_several_bricks() {
    let mut builder = RenkoBarBuilder::with_step(3, Decimal::ONE);
    let _ = builder.push(&print(0, 10));
    let _ = builder.push(&print(1, 17));
}

#[test]
fn one_absurd_print_closes_at_most_the_cap_and_the_next_carries_on() {
    let mut builder = RenkoBarBuilder::with_step(3, Decimal::ONE);
    let mut closed = Vec::new();
    builder.push_into(&print(0, 10), &mut closed);
    builder.push_into(&print(1, 10_000_000), &mut closed);
    assert_eq!(closed.len(), MAX_BRICKS_PER_PRINT);
    let last = closed.last().unwrap().close;
    builder.push_into(&print(2, 10_000_000), &mut closed);
    assert_eq!(closed.len(), 2 * MAX_BRICKS_PER_PRINT);
    assert_eq!(
        closed[MAX_BRICKS_PER_PRINT].open, last,
        "the next print continues from the last level cleared"
    );
}

#[test]
fn a_price_at_the_edge_of_decimal_does_not_panic() {
    let mut builder = RenkoBarBuilder::with_step(3, Decimal::ONE);
    let mut closed = Vec::new();
    builder.push_into(&print(0, 10), &mut closed);
    let mut extreme = print(1, 0);
    extreme.price = Decimal::MAX;
    builder.push_into(&extreme, &mut closed);
    extreme.price = Decimal::MIN;
    builder.push_into(&extreme, &mut closed);
    assert!(closed.len() <= 2 * MAX_BRICKS_PER_PRINT);
}

#[test]
fn the_brick_height_is_n_minus_one_steps() {
    let builder = RenkoBarBuilder::with_step(50, Decimal::from(5));
    assert_eq!(builder.brick_height(), Some(Decimal::from(245)));
    assert_eq!(RenkoBarBuilder::new(50).brick_height(), None);
}

#[test]
#[should_panic(expected = "a Renko brick needs at least 2 ticks")]
fn one_tick_is_refused() {
    let _ = RenkoBarBuilder::new(1);
}

/// Every brick `prices` close through a builder that reads its own step.
fn read(prices: &[i64]) -> (RenkoBarBuilder, Vec<Bar>) {
    let mut builder = RenkoBarBuilder::new(3);
    let mut closed = Vec::new();
    for (i, price) in prices.iter().enumerate() {
        builder.push_into(&print(i as u64, *price), &mut closed);
    }
    (builder, closed)
}

#[test]
fn sixty_three_distances_hold_every_print_and_the_sixty_fourth_reads_the_step() {
    // `STEP_EVIDENCE_DISTANCES` is pinned here, so the counts are written
    // out: phrased against the constant, this would pass at any value.
    // One-point moves inside the cell [100, 102] break no level.
    let mut prices: Vec<i64> = (0..64).map(|i| 100 + i % 2).collect();
    let (held, closed) = read(&prices);
    assert!(closed.is_empty());
    assert_eq!(held.step(), None, "sixty-three distances");
    assert_eq!(held.diagnostics().held_prints, 64);
    assert_eq!(held.partial().map(|bar| bar.trade_count), Some(64));

    prices.push(100);
    let (read, closed) = read(&prices);
    assert!(closed.is_empty(), "the prints still break no level");
    assert_eq!(read.step(), Some(Decimal::ONE), "the sixty-fourth distance");
    assert_eq!(read.diagnostics(), BarBuilderDiagnostics::default());
    assert_eq!(read.partial().map(|bar| bar.trade_count), Some(65));
}

#[test]
fn the_held_prints_are_cut_from_the_first_as_a_told_builder_cuts_them() {
    // A climb of one point a print: the sixty-fifth print shows the step
    // and cuts every brick the climb closed, each holding its own prints.
    let prices: Vec<i64> = (100..=164).collect();
    let (read, closed) = read(&prices);
    let (told, expected) = bricks(&prices);
    assert_eq!(closed.len(), 31);
    assert_eq!(closed, expected);
    assert_eq!(read.partial(), told.partial());
    assert_eq!(closed[0].trade_count, 3, "the cell held 100, 101 and 102");
    assert!(closed[1..].iter().all(|brick| brick.trade_count == 2));
}

#[test]
fn the_print_that_reads_the_step_counts_the_bricks_its_held_prints_closed() {
    // One point a print through 163 closes 31 bricks while held; 170, the 64th distance, reads
    // the step, cuts them and clears three levels of its own: three closes, the 31 before them
    // history.
    let mut builder = RenkoBarBuilder::new(3);
    let mut closed = Vec::new();
    for (i, price) in (100..164).enumerate() {
        assert_eq!(builder.push_into(&print(i as u64, price), &mut closed), 0);
    }
    assert!(closed.is_empty(), "every print is held");
    let late = builder.push_into(&print(64, 170), &mut closed);
    assert_eq!((closed.len(), late), (34, 31));
    assert_eq!(
        levels(&closed[31]),
        (Decimal::from(162), Decimal::from(164))
    );
    // Frozen, the step holds nothing back: every brick is the print's own.
    assert_eq!(builder.push_into(&print(65, 180), &mut closed), 0);
    assert_eq!(closed.len(), 39);
}

#[test]
fn the_step_is_reported_as_inferred_once_the_prints_have_shown_it() {
    let (held, _) = read(&(0..64).map(|i| 100 + i % 2).collect::<Vec<_>>());
    assert_eq!(held.inferred_price_step(), None, "sixty-three distances");
    let (read, _) = read(&(0..65).map(|i| 100 + i % 2).collect::<Vec<_>>());
    assert_eq!(read.inferred_price_step(), Some(Decimal::ONE));
    assert_eq!(
        RenkoBarBuilder::with_step(3, Decimal::ONE).inferred_price_step(),
        None,
        "a step the caller states is not one the builder inferred"
    );
}

#[test]
fn a_print_off_the_frozen_grid_is_counted_and_cut_on_it() {
    // Two-point moves freeze a two-point step: four-point bricks. The
    // one-point print after it is evidence the step was too coarse; it
    // is counted, not followed, so nothing already cut moves.
    let mut prices: Vec<i64> = (0..65).map(|i| 100 + 2 * (i % 2)).collect();
    prices.extend([105, 110]);
    let (read, closed) = read(&prices);
    assert_eq!(read.step(), Some(Decimal::TWO));
    assert_eq!(read.diagnostics().off_grid_prints, 1);
    let mut told = RenkoBarBuilder::with_step(3, Decimal::TWO);
    let mut expected = Vec::new();
    for (i, price) in prices.iter().enumerate() {
        told.push_into(&print(i as u64, *price), &mut expected);
    }
    assert_eq!(closed, expected);
    assert_eq!(levels(&closed[0]), (Decimal::from(100), Decimal::from(104)));
}
