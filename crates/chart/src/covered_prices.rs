//! Beside a closed price axis the prices are written over the plot: one that
//! would cover a candle is left out, and its line stays.

use crate::candle_scene::BarSlot;
use crate::geometry::PriceScale;
use quantick_appearance::scene::ScenePrim;
use rust_decimal::prelude::ToPrimitive as _;
use std::collections::BTreeSet;

/// Points of overlap that hide a price, and of clear room that bring it back,
/// so a ticking candle does not blink it.
const HIDE_AT: f32 = 1.0;
const SHOW_AT: f32 = 3.0;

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

    /// `prims` without the price tags that cover a candle. A tag is its plate
    /// and the text after it: give it only tags that may be left out.
    #[must_use]
    pub fn uncovered(&mut self, prims: &[ScenePrim]) -> Vec<ScenePrim> {
        prims
            .chunk_by(|_, next| matches!(next, ScenePrim::Text(_)))
            .filter(|tag| !self.covers(tag))
            .flatten()
            .cloned()
            .collect()
    }

    fn covers(&mut self, tag: &[ScenePrim]) -> bool {
        let [
            ScenePrim::Rect(at, ..) | ScenePrim::Plate(at, ..),
            ScenePrim::Text(run),
            ..,
        ] = tag
        else {
            return false;
        };
        let grow = if self.hidden.contains(&run.text) {
            SHOW_AT
        } else {
            -HIDE_AT
        };
        let covers = self.candles.iter().any(|candle| {
            at[0] - grow <= candle[2]
                && at[2] + grow >= candle[0]
                && at[1] - grow <= candle[3]
                && at[3] + grow >= candle[1]
        });
        if covers {
            self.hidden.insert(run.text.clone());
        } else {
            self.hidden.remove(&run.text);
        }
        covers
    }
}

#[cfg(test)]
#[path = "covered_prices_tests.rs"]
mod covered_prices_tests;
