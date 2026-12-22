//! Keeping the last price on screen while a pane follows live: how far a
//! manual price frame slides each frame, never its span. A price in the
//! frame's dead zone moves nothing; past it the frame eases until the price
//! rests again. A hand on the frame wins until it lets go. The caller
//! supplies the elapsed time; nothing here reads a clock.
//!
//! Positions are fractions of the half span from the frame's middle: `0` is
//! mid-height, `±1` the pane's edges.

use crate::constants::{
    FOLLOW_DEAD_ZONE, FOLLOW_EASE_SECONDS, FOLLOW_MAX_STEP_SECONDS, FOLLOW_REST_LIMIT,
    FOLLOW_SETTLED,
};

/// Whose the frame is now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Hand {
    /// Nobody holds it: it follows the price.
    #[default]
    Off,
    /// Moved by hand or by a named call and not judged yet. `price` when the
    /// move chose a price framing, not the vertical wobble of a time pan.
    Moving { price: bool },
    /// The trader left the price off screen: nothing slides until a return.
    Away,
}

/// What a manual price frame remembers about following the last price.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct PriceFollow {
    hand: Hand,
    /// Where the trader left the price when that is outside the dead zone:
    /// its rest on that side instead of mid-height.
    rest: f64,
    sliding: bool,
}

impl PriceFollow {
    /// The frame moved by a hand or a call; `price` as in [`Hand::Moving`].
    pub(crate) fn framed(&mut self, price: bool) {
        self.hand = match self.hand {
            Hand::Away if !price => return,
            Hand::Moving { price: chose } => Hand::Moving {
                price: chose || price,
            },
            _ => Hand::Moving { price },
        };
        self.sliding = false;
    }

    /// Whether the trader left the price off screen, so nothing slides.
    pub(crate) fn is_away(self) -> bool {
        self.hand == Hand::Away
    }

    pub(crate) fn is_sliding(self) -> bool {
        self.sliding
    }

    /// The price shift that keeps `price` on the frame `(lo, hi)` after `dt`
    /// seconds; `0` when nothing moves. `held` while a pointer button is down.
    pub(crate) fn step(&mut self, (lo, hi): (f64, f64), price: f64, held: bool, dt: f32) -> f64 {
        let half = (hi - lo) / 2.0;
        let at = (price - f64::midpoint(lo, hi)) / half;
        if !at.is_finite() {
            return 0.0;
        }
        if let Hand::Moving { price: chose } = self.hand {
            if held {
                return 0.0;
            }
            if chose && at.abs() > 1.0 {
                self.hand = Hand::Away;
            } else {
                self.hand = Hand::Off;
                let outside = at.abs() > FOLLOW_DEAD_ZONE;
                self.rest = if outside {
                    at.clamp(-FOLLOW_REST_LIMIT, FOLLOW_REST_LIMIT)
                } else {
                    0.0
                };
            }
        }
        if self.is_away() {
            return 0.0;
        }
        let same_side = self.rest * at > 0.0;
        if !self.sliding {
            let limit = if same_side {
                f64::midpoint(self.rest.abs(), 1.0)
            } else {
                FOLLOW_DEAD_ZONE
            };
            if at.abs() <= limit {
                return 0.0;
            }
        }
        if !same_side {
            self.rest = 0.0;
        }
        let dt = if dt.is_nan() { 0.0 } else { f64::from(dt) };
        let dt = dt.clamp(0.0, FOLLOW_MAX_STEP_SECONDS);
        let mut next = self.rest + (at - self.rest) * (-dt / FOLLOW_EASE_SECONDS).exp();
        if next.abs() > 1.0 {
            next = FOLLOW_REST_LIMIT.copysign(at);
        }
        self.sliding = (next - self.rest).abs() > FOLLOW_SETTLED;
        (at - next) * half
    }
}

#[cfg(test)]
#[path = "price_follow_tests.rs"]
mod price_follow_tests;
