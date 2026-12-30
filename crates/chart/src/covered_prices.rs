//! Beside a closed price axis the prices are written over the plot: one that
//! would cover a candle is left out, and its line stays.

use crate::candle_scene::BarSlot;
use crate::geometry::PriceScale;
use quantick_appearance::scene::ScenePrim;
use rust_decimal::prelude::ToPrimitive as _;
use std::collections::BTreeSet;

/// This frame's candles, and the prices they keep off the plot.
#[derive(Default)]
pub struct CoveredPrices {
    candles: Vec<[f32; 4]>,
    hidden: BTreeSet<String>,
}

impl CoveredPrices {
    /// Forget last frame's candles.
    pub fn clear(&mut self) {
        self.candles.clear();
    }

    /// A candle painted this frame, high to low across its slot.
    pub fn candle(&mut self, slot: BarSlot, bar: &quantick_engine::Bar, scale: &PriceScale) {
        let [high, low] = [bar.high, bar.low].map(|price| price.to_f64().unwrap_or(0.0));
        let (top, bottom) = scale.band(high, low);
        let (left, right) = (slot.xc - slot.half_width, slot.xc + slot.half_width);
        self.candles.push([left, top, right, bottom]);
    }

    /// `prims` without the tags (a plate and its text) that cover a candle. A
    /// price hides at 1pt of overlap and returns 3pt clear, so ticks do not blink it.
    #[must_use]
    pub fn uncovered(&mut self, prims: &[ScenePrim]) -> Vec<ScenePrim> {
        let tags = prims.chunk_by(|_, next| matches!(next, ScenePrim::Text(_)));
        let shown = tags.filter(|tag| {
            let [
                ScenePrim::Rect(at, ..) | ScenePrim::Plate(at, ..),
                ScenePrim::Text(run),
                ..,
            ] = tag
            else {
                return true;
            };
            let grow = if self.hidden.remove(&run.text) {
                3.0
            } else {
                -1.0
            };
            let covers = self.candles.iter().any(|&[left, top, right, bottom]| {
                at[0] - grow <= right
                    && at[2] + grow >= left
                    && at[1] - grow <= bottom
                    && at[3] + grow >= top
            });
            if covers {
                self.hidden.insert(run.text.clone());
            }
            !covers
        });
        shown.flatten().cloned().collect()
    }
}

#[cfg(test)]
#[path = "covered_prices_tests.rs"]
mod covered_prices_tests;
