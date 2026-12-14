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

    /// The step that keeps a curve under `max_points` points; at least 1.
    #[must_use]
    pub fn stride(&self, max_points: usize) -> usize {
        self.trades().div_ceil(max_points.max(1)).max(1)
    }

    /// The indices a curve draws at `stride`: the start, every
    /// `stride`-th trade, and always the last.
    #[must_use]
    pub fn drawn(&self, stride: usize) -> Vec<usize> {
        let n = self.trades();
        let mut drawn = vec![0];
        while let Some(&last) = drawn.last().filter(|&&last| last < n) {
            drawn.push((last + stride.max(1)).min(n));
        }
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
