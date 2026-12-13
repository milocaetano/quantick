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
fn a_downsampled_curve_keeps_the_start_and_the_last_trade() {
    let long = walk(&[1; 7]);
    assert_eq!(long.stride(3), 3);
    assert_eq!(long.drawn(3), vec![0, 3, 6, 7]);
    assert_eq!(long.drawn(1).len(), 8);
    assert_eq!(walk(&[]).drawn(1), vec![0], "no trades, the start alone");
}
