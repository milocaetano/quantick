//! The force-bar ruler: is this closed bar an institutional push?
//!
//! The ruler is the one the trader already trusts on the chart — the
//! embedded `force_bar.pine` (itself a port of the TradingView original in
//! `.claude/refs/`): a bar is *force* when its body sits inside a closed
//! band of `min_factor`× to `max_factor`× the simple average of the last
//! `window` bodies, **including the bar being judged**, exactly like
//! `ta.sma(body, window)` on the closing bar. A body above the band is
//! *exhaustion* — too big to chase, by design — and a body below it is
//! quiet. The average needs a full window before any verdict counts, and a
//! flat average (all-doji history) yields no verdict at all rather than a
//! division by zero dressed as one.

use std::collections::VecDeque;

use quantick_engine::{Bar, Side};
use rust_decimal::Decimal;

/// The force-bar band, mirroring the `force_bar.pine` inputs — plus one
/// gate the script never needed on time candles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceParams {
    /// How many bodies the average looks back over (the script's
    /// "Periodo da media"). Must be at least 1.
    pub window: usize,
    /// Lower edge of the band, as a multiple of the average body.
    pub min_factor: Decimal,
    /// Upper edge of the band (inclusive). Above it the bar is exhaustion,
    /// not force.
    pub max_factor: Decimal,
    /// Absolute floor on the candle's full `high - low` **range**
    /// (wicks included), in price units. Zero disables it. Named to match
    /// [`ForceBar::range`], which is the same measurement on a bar that passed.
    ///
    /// The relative band alone is honest on time candles but promiscuous
    /// on activity-cut bars: a volume bar carries the same volume as every
    /// neighbour by construction, congestion shrinks the average body, and
    /// a 35-point body reads "1.7× force". An elephant has a size, not
    /// only a ratio.
    ///
    /// **The measurement that justified this floor was taken against the
    /// body, not the range.** On a WINV26 session the bare band marked 247
    /// of 1,355 bars as force and a 100-point *body* floor left 7. That
    /// figure does not carry over: a range floor admits every bar the body
    /// floor did and more, because `high - low >= |close - open|` always.
    /// Quoting 7 for this gate would be an inferred number wearing a
    /// measured one's clothes. The honest statement is that this floor is
    /// **looser than the one that was measured**, by an amount nobody has
    /// measured yet, and `a_congested_tape_admits_more_than_the_body_floor_did`
    /// shows the shape of the difference.
    ///
    /// **This floor measures the whole candle while the ratio band above
    /// measures the body**, and the mismatch is deliberate — a trader's
    /// decision, recorded rather than inferred. The two gates object to
    /// different things: the band refuses a bar that is small *next to its
    /// neighbours*, the floor refuses one that is small *in price*. A body
    /// of 95 on a candle reaching 140 is a real push held by neither.
    ///
    /// **The floor also moves risk per trade, not only signal count.** The
    /// bracket projects off [`ForceBar::range`] — the same `high - low`
    /// this floor now measures — so a bar admitted on its candle rather
    /// than its body arms a stop sized by that candle. A 25-point push
    /// inside a 140-point range is refused by a 100-point *body* floor and
    /// admitted by a 100-point range floor, and the order it arms carries
    /// `sl_mult × 140` of stop for a body that travelled 25. That is a
    /// consequence of the measurement, not a defect in it, and it is
    /// written here because every other paragraph about this floor talks
    /// about how many bars it admits and none of them said what those bars
    /// cost.
    ///
    /// The cost is named because it is real: a wick-dominated doji reaches
    /// far and closes nowhere, so it clears this floor on reach alone. What
    /// still has to admit it is the ratio band, and a doji's body makes a
    /// small ratio, so the two gates in series stay narrower than this one
    /// read alone. A setup wanting the *body* itself to carry a minimum
    /// size needs a second floor, which this ruler does not ship until
    /// someone asks for it.
    pub min_range: Decimal,
}

impl ForceParams {
    /// The script's shipped defaults: body between 1.5× and 2.5× the
    /// average of 20 bodies, no absolute floor — faithful to the
    /// TradingView original. Consumers pick their own floor per
    /// instrument (the app's preset form defaults to 100 points).
    #[must_use]
    pub fn default_band() -> Self {
        Self {
            window: 20,
            min_factor: Decimal::new(15, 1),
            max_factor: Decimal::new(25, 1),
            min_range: Decimal::ZERO,
        }
    }
}

/// A closed bar the ruler judged to be force, with the measurements the
/// projection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceBar {
    /// Direction of the push: `Buy` when the bar closed above its open.
    pub side: Side,
    /// `|close - open|`.
    pub body: Decimal,
    /// `high - low` — the projection ruler for brackets.
    pub range: Decimal,
    /// `body / average body`, the band position that made it force.
    pub ratio: Decimal,
}

/// Why a closed bar did or did not fire, for badges and tooltips — the
/// data-honesty companion to [`ForceWindow::classify`]. A strategy that
/// stays silent about *why* it is not firing reads as broken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarVerdict {
    /// Fewer than `window` bodies seen; the average is not real yet.
    Warmup {
        seen: usize,
        window: usize,
    },
    /// The average body is zero (an all-doji window): no ratio exists.
    FlatAverage,
    /// The bar has no direction (`close == open`), so it cannot push.
    NoSide,
    /// Body below the band.
    Quiet {
        ratio: Decimal,
    },
    Force(ForceBar),
    /// Ratio inside the band but the candle's range under the absolute
    /// floor — the bar the *relative* ruler would call force and the
    /// elephant gate holds. Distinct from [`BarVerdict::Quiet`] so the
    /// badge can say which rule held it: "quiet 1.7×" over a bar visibly
    /// inside the band reads as a broken ruler.
    ///
    /// `range` is the measurement that was refused (`high - low`), so a
    /// badge can print the number the trader would have to change. It is
    /// deliberately not the body: reporting a figure the gate did not
    /// consult is how a trader ends up tuning the wrong input.
    UnderFloor {
        ratio: Decimal,
        range: Decimal,
    },
    /// Body above the band — too big to chase.
    Exhaustion {
        side: Side,
        ratio: Decimal,
    },
}

/// Upper bound on the *pre-allocation* a window asks for, not on the
/// window itself — far above any real ruler (the shipped input caps at
/// 500), low enough that a corrupt config cannot turn a click into a
/// multi-gigabyte allocation.
const PREALLOC_CAP: usize = 4096;

/// Incremental body window: the running state behind the ruler.
///
/// Push every closed bar exactly once, in series order; the verdict for a
/// bar includes that bar's own body in the average, like the script's
/// `ta.sma` on the closing bar.
#[derive(Debug, Clone)]
pub struct ForceWindow {
    params: ForceParams,
    bodies: VecDeque<Decimal>,
    sum: Decimal,
}

impl ForceWindow {
    /// A fresh window. `window == 0` is clamped to 1: an average over
    /// nothing is not a thing this ruler pretends to compute.
    #[must_use]
    pub fn new(params: ForceParams) -> Self {
        let params = ForceParams {
            window: params.window.max(1),
            ..params
        };
        Self {
            // Capacity is a hint, never a promise to a hand-edited config:
            // an absurd window still *works* (the deque grows), it just
            // does not pre-allocate the absurdity.
            bodies: VecDeque::with_capacity(params.window.min(PREALLOC_CAP)),
            sum: Decimal::ZERO,
            params,
        }
    }

    #[must_use]
    pub fn params(&self) -> &ForceParams {
        &self.params
    }

    /// Bodies currently in the window (for warmup badges).
    #[must_use]
    pub fn seen(&self) -> usize {
        self.bodies.len()
    }

    /// Fold one closed bar in and judge it.
    pub fn classify(&mut self, bar: &Bar) -> BarVerdict {
        // Read the verdict *before* folding, out of the arithmetic the fold
        // is about to perform. The closed bar's answer and the forming
        // bar's provisional one then come from one ruler rather than two
        // that agree today — see [`Self::weigh`].
        let verdict = self.weigh(bar);
        let body = (bar.close - bar.open).abs();
        self.bodies.push_back(body);
        self.sum = self.sum.saturating_add(body);
        if self.bodies.len() > self.params.window
            && let Some(evicted) = self.bodies.pop_front()
        {
            self.sum -= evicted;
        }
        verdict
    }

    /// Judge a bar **without** folding it in.
    ///
    /// This is how the bar still forming is read. The alarm needs a verdict
    /// on a bar that has not closed, and folding one in would drop a body
    /// that is still moving into the average every later bar is measured
    /// against — the ruler would be judging against its own unfinished
    /// readings. The answer is deliberately the *same* one
    /// [`Self::classify`] gives, because that method is written in terms of
    /// this one: a provisional reading from a second ruler would be a
    /// different signal wearing the same name.
    #[must_use]
    pub fn weigh(&self, bar: &Bar) -> BarVerdict {
        let body = (bar.close - bar.open).abs();

        // What the window would hold with this bar folded in: one body
        // longer, capped at the window, oldest evicted once it is full.
        let filled = (self.bodies.len() + 1).min(self.params.window);
        let mut sum = self.sum.saturating_add(body);
        if self.bodies.len() + 1 > self.params.window
            && let Some(oldest) = self.bodies.front()
        {
            sum -= *oldest;
        }

        if filled < self.params.window {
            return BarVerdict::Warmup {
                seen: filled,
                window: self.params.window,
            };
        }
        let average = sum / Decimal::from(self.params.window as u64);
        if average <= Decimal::ZERO {
            return BarVerdict::FlatAverage;
        }
        let ratio = body / average;
        let side = if bar.close > bar.open {
            Side::Buy
        } else if bar.close < bar.open {
            Side::Sell
        } else {
            return BarVerdict::NoSide;
        };
        let (min, max) = ordered_band(&self.params);
        if ratio > max {
            BarVerdict::Exhaustion { side, ratio }
        } else if ratio < min {
            BarVerdict::Quiet { ratio }
        } else if bar.high.saturating_sub(bar.low) >= self.params.min_range {
            BarVerdict::Force(ForceBar {
                side,
                body,
                // The candle's own range, which the floor just judged and the
                // bracket projection rides on. Computed here rather than at
                // the top of `weigh`: every bar the ruler sees passes through
                // this method, warmup and quiet ones included, and they do not
                // need it. `saturating_sub` for the same reason the running
                // sum below saturates — an extreme bar should produce a
                // verdict, not abort the kernel.
                range: bar.high.saturating_sub(bar.low),
                ratio,
            })
        } else {
            // Inside the band but under the absolute floor: a ratio without
            // a size is not an elephant — and the verdict says which rule
            // held it, because "quiet" over a band-clearing bar is a lie.
            BarVerdict::UnderFloor {
                ratio,
                range: bar.high.saturating_sub(bar.low),
            }
        }
    }
}

/// The script tolerates swapped band edges (`math.min`/`math.max` on the
/// inputs); so does the ruler.
fn ordered_band(params: &ForceParams) -> (Decimal, Decimal) {
    if params.min_factor <= params.max_factor {
        (params.min_factor, params.max_factor)
    } else {
        (params.max_factor, params.min_factor)
    }
}

#[cfg(test)]
#[path = "force_tests.rs"]
mod force_tests;
