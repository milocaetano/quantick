//! The equity curve's shape in data space — trade index against equity —
//! so the window only maps points to pixels.

use super::readout::EquityWalk;

/// One filled area between a walk and zero, as `(trade index, equity)`
/// corners: a gain's area or a loss's, never both.
#[derive(Debug, Clone, PartialEq)]
pub struct FillPiece {
    pub corners: Vec<(f32, f32)>,
    pub gain: bool,
}

impl EquityWalk {
    /// Trades walked; the walk holds one point more.
    #[must_use]
    pub fn trades(&self) -> usize {
        self.plot.len().saturating_sub(1)
    }

    /// The diverging fill to zero under the drawn line: each step one
    /// piece, or two split at the exact zero crossing.
    #[must_use]
    pub fn fill_pieces(&self) -> Vec<FillPiece> {
        self.drawn
            .windows(2)
            .flat_map(|pair| {
                let (x0, x1) = (pair[0] as f32, pair[1] as f32);
                step(x0, x1, self.plot[pair[0]], self.plot[pair[1]])
            })
            .collect()
    }
}

/// At most the plot budget of vertices, retaining each bucket's extremes.
pub(super) fn sample(plot: &[f32], budget: usize, drawdown: Option<(usize, usize)>) -> Vec<usize> {
    if plot.len() <= budget {
        return (0..plot.len()).collect();
    }
    let n = plot.len() - 1;
    let reserved = if drawdown.is_some() { 4 } else { 2 };
    let stride = (n - 1).div_ceil((budget - reserved) / 2);
    let mut drawn = vec![0];
    for start in (1..n).step_by(stride) {
        let mut low = start;
        let mut high = start;
        for i in start + 1..start.saturating_add(stride).min(n) {
            if plot[i] < plot[low] {
                low = i;
            }
            if plot[i] > plot[high] {
                high = i;
            }
        }
        drawn.push(low.min(high));
        if low != high {
            drawn.push(low.max(high));
        }
    }
    drawn.push(n);
    if let Some((peak, trough)) = drawdown {
        for at in [peak, trough] {
            if let Err(index) = drawn.binary_search(&at) {
                drawn.insert(index, at);
            }
        }
    }
    drawn
}

/// The fill under one step, from `a` at `x0` to `b` at `x1`.
fn step(x0: f32, x1: f32, a: f32, b: f32) -> Vec<FillPiece> {
    if a == 0.0 && b == 0.0 {
        return Vec::new();
    }
    if (a >= 0.0) == (b >= 0.0) {
        let gain = if a == 0.0 { b } else { a } >= 0.0;
        return vec![FillPiece {
            corners: vec![(x0, a), (x1, b), (x1, 0.0), (x0, 0.0)],
            gain,
        }];
    }
    let crossing = x0 + (x1 - x0) * (a / (a - b));
    vec![
        FillPiece {
            corners: vec![(x0, a), (crossing, 0.0), (x0, 0.0)],
            gain: a >= 0.0,
        },
        FillPiece {
            corners: vec![(crossing, 0.0), (x1, b), (x1, 0.0)],
            gain: b >= 0.0,
        },
    ]
}

#[cfg(test)]
mod tests {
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
        let pieces = walk(&[30, -40]).fill_pieces();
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
        assert!(walk(&[0, 0]).fill_pieces().is_empty());
    }

    #[test]
    fn the_reported_drawdown_stays_on_the_line_after_an_earlier_bucket_minimum() {
        let mut deltas = vec![0; super::super::layout::CURVE_MAX_POINTS + 1];
        deltas[..4].copy_from_slice(&[-100, 1100, -1090, 990]);
        let walk = walk(&deltas);
        let (peak, trough, depth) = walk.drawdown.unwrap();
        assert_eq!((peak, trough, depth), (2, 3, Decimal::from(1090)));
        assert!(walk.drawn.contains(&1), "earlier bucket minimum");
        assert!(walk.drawn.contains(&peak) && walk.drawn.contains(&trough));
        assert!(walk.drawn.len() <= super::super::layout::CURVE_MAX_POINTS);
    }

    #[test]
    fn a_downsampled_curve_keeps_the_start_and_the_last_trade() {
        let swings = walk(&[2, 8, -25, 17, -8, 15, -11, 1]);
        assert_eq!(sample(&swings.plot, 6, None), vec![0, 2, 3, 5, 6, 8]);
        assert_eq!(walk(&[]).drawn, vec![0]);
        assert_eq!(swings.drawn, (0..=8).collect::<Vec<_>>());
    }
}
