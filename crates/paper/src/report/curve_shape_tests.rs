use super::*;
use crate::pnl::PnlPrimary;
use rust_decimal::Decimal;

fn walk(values: &[i64]) -> EquityWalk {
    EquityWalk::walk(
        values.iter().map(|value| Decimal::from(*value)),
        PnlPrimary::PointsTimesQty,
        "pts".to_owned(),
    )
}

#[test]
fn a_step_across_zero_splits_at_the_exact_crossing() {
    // 0 -> +30 -> -10: a gain, then a step crossing zero at 3/4.
    let pieces = walk(&[30, -40]).fill_pieces(1);
    assert_eq!(
        pieces,
        vec![
            FillPiece {
                corners: vec![(0.0, 0.0), (1.0, 30.0), (1.0, 0.0), (0.0, 0.0)],
                gain: true,
            },
            FillPiece {
                corners: vec![(1.0, 30.0), (1.75, 0.0), (1.0, 0.0)],
                gain: true,
            },
            FillPiece {
                corners: vec![(1.75, 0.0), (2.0, -10.0), (2.0, 0.0)],
                gain: false,
            },
        ]
    );
}

#[test]
fn a_flat_walk_on_zero_fills_nothing() {
    assert!(walk(&[0, 0]).fill_pieces(1).is_empty());
}

#[test]
fn a_downsampled_curve_keeps_its_ends_and_every_swing() {
    // 1, 2, 3, then a dip to -47 and straight back, and on up to 38.
    let mut values = [1; 40];
    (values[3], values[4]) = (-50, 50);
    let long = walk(&values);
    let stride = long.stride(12);
    assert_eq!(stride, 10);
    let drawn = long.drawn(stride);
    assert_eq!(drawn, vec![0, 3, 4, 10, 11, 20, 21, 30, 31, 40]);
    assert!(drawn.len() <= 12);
    assert_eq!(long.plot[4], long.low, "the dip is drawn");
    assert_eq!(long.stride(40), 1);
    assert_eq!(long.drawn(1).len(), 41, "every trade while they fit");
    assert_eq!(walk(&[]).drawn(1), vec![0], "no trades, the start alone");
}
