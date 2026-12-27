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

    /// How many trades share one step of a curve kept to `max_points`
    /// points: 1 while every trade fits.
    #[must_use]
    pub fn stride(&self, max_points: usize) -> usize {
        let trades = self.trades();
        if trades <= max_points {
            return 1;
        }
        // Two points a step, beside the ends and the drawdown's peak and trough.
        trades.div_ceil((max_points / 2).saturating_sub(2).max(1))
    }

    /// The indices a curve draws at `stride`: the start, the lowest and the
    /// highest trade of every `stride`, the deepest drawdown's peak and
    /// trough, and always the last.
    #[must_use]
    pub fn drawn(&self, stride: usize) -> Vec<usize> {
        let n = self.trades();
        if stride <= 1 {
            return (0..=n).collect();
        }
        let mut drawn = vec![0, n];
        if let Some((peak, trough, _)) = self.drawdown {
            drawn.extend([peak, trough]);
        }
        for (step, values) in self.plot[1..].chunks(stride).enumerate() {
            let (mut low, mut high) = (0, 0);
            for (at, value) in values.iter().enumerate() {
                if *value < values[low] {
                    low = at;
                }
                if *value > values[high] {
                    high = at;
                }
            }
            drawn.extend([low, high].map(|at| 1 + step * stride + at));
        }
        drawn.sort_unstable();
        drawn.dedup();
        drawn
    }

    /// The diverging fill to zero under the drawn line: each step one
    /// piece, or two split at the exact zero crossing.
    #[must_use]
    pub fn fill_pieces(&self, stride: usize) -> Vec<FillPiece> {
        self.drawn(stride)
            .windows(2)
            .flat_map(|pair| {
                let (x0, x1) = (pair[0] as f32, pair[1] as f32);
                step(x0, x1, self.plot[pair[0]], self.plot[pair[1]])
            })
            .collect()
    }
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
#[path = "curve_shape_tests.rs"]
mod curve_shape_tests;
