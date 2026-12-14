//! The human half of the setup: a price region the machine never invents.

use quantick_engine::{Bar, Side};
use rust_decimal::Decimal;

/// A price band, drawn by a human on the chart (or fixed by a backtest
/// config). The kernel only ever *tests* against it; deciding where it sits
/// is the judgement this crate exists to leave with the trader.
///
/// Time validity is deliberately not here: whether the drawing still covers
/// "now" is a question about the drawing's anchors, which the caller answers
/// per closed bar (`region_active`). Price containment is the half that is
/// identical for chart and backtest, so it lives in the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    low: Decimal,
    high: Decimal,
}

/// How a trigger bar's *body* met the region, read from the point of view
/// of a trade on one side.
///
/// The bar's wicks are deliberately not consulted. A shadow poking into the
/// band is the market probing the level and being refused; the trader's
/// rule is that crossing means **open to close**, so that is what this
/// answers. The state machine turns the answer into an order (or into a
/// named reason not to place one); the geometry lives here, once, for the
/// chart and the backtest both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyCut {
    /// The close landed inside the band. Whatever the open did — above it,
    /// below it, inside it — the bar finished in the zone the human drew,
    /// and that is the market entry.
    ClosedInside,
    /// The body crossed the edge the trade pushes towards and finished
    /// past it: the open sat on the region's side of `edge`, the close
    /// beyond it. `edge` is the price the tape must come back to for the
    /// retest.
    CutThrough { edge: Decimal },
    /// The close sits past that same edge — but so did the open. The body
    /// travelled entirely beyond the region without ever crossing into it,
    /// so there is no cut and no edge to rest an order on.
    NoCut,
    /// The close sits past the *opposite* edge, the side the trade would be
    /// pushing away from. A sell bar closing above a sell zone cut nothing
    /// downward.
    ClosedAway,
}

impl Region {
    /// Build from any two edge prices; the order is normalised so a
    /// rectangle drawn upward and one drawn downward mean the same band.
    #[must_use]
    pub fn new(a: Decimal, b: Decimal) -> Self {
        Self {
            low: a.min(b),
            high: a.max(b),
        }
    }

    #[must_use]
    pub fn low(&self) -> Decimal {
        self.low
    }

    #[must_use]
    pub fn high(&self) -> Decimal {
        self.high
    }

    /// Inclusive containment: a close sitting exactly on the drawn edge is
    /// inside the region the human drew.
    #[must_use]
    pub fn contains(&self, price: Decimal) -> bool {
        price >= self.low && price <= self.high
    }

    /// Judge one trigger bar's body against the band, for a trade on
    /// `side`. See [`BodyCut`] for what each answer means.
    ///
    /// The whole bar is taken rather than two prices because the argument
    /// order would otherwise carry the entire meaning of the verdict:
    /// transposing open and close turns a bar that cut nothing into one
    /// that rests a limit order, and two adjacent `Decimal`s cannot be
    /// transposed wrongly if they are never passed apart. The bar's `high`
    /// and `low` are deliberately not read — that is the whole point of
    /// the rule.
    ///
    /// The edge is inclusive on both tests, exactly as [`Self::contains`]
    /// reads it: a price resting on the drawn line is inside the region the
    /// human drew. So a bar opening *on* the low and closing below it did
    /// leave the band, and cuts.
    #[must_use]
    pub fn body_cut(&self, side: Side, bar: &Bar) -> BodyCut {
        if self.contains(bar.close) {
            return BodyCut::ClosedInside;
        }
        // The edge a trade leaves through: a sell exits the band downward
        // at the low, a buy upward at the high. `open_on_region_side` is
        // not "the open was inside the band" — an open far above a sell
        // region is outside it and still on the region's side of the low,
        // which is exactly what makes the bar's travel a crossing.
        let (edge, closed_beyond, open_on_region_side) = match side {
            Side::Sell => (self.low, bar.close < self.low, bar.open >= self.low),
            Side::Buy => (self.high, bar.close > self.high, bar.open <= self.high),
        };
        if !closed_beyond {
            return BodyCut::ClosedAway;
        }
        if open_on_region_side {
            BodyCut::CutThrough { edge }
        } else {
            BodyCut::NoCut
        }
    }
}

#[cfg(test)]
#[path = "region_tests.rs"]
mod region_tests;
