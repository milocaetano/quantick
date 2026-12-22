//! Keeping the last price on screen while a pane follows live: how far the
//! price range slides each frame, never its span. A price anywhere but in the
//! strip along the top or bottom edge moves nothing; there the range slides
//! just enough to bring it out. While the trader works on the pane, and for a
//! while after, nothing moves. The caller supplies the clock.
//!
//! Positions are fractions of the half span from the range's middle: `0` is
//! mid-height, `±1` the pane's edges.

use crate::constants::{
    FOLLOW_EDGE, FOLLOW_EDGE_MAX, FOLLOW_EDGE_MIN_PT, FOLLOW_FIRST_STEP_SECONDS, FOLLOW_GUARD,
    FOLLOW_MAX_STEP_SECONDS, FOLLOW_PULL, FOLLOW_QUIET_SECONDS, FOLLOW_SETTLED, FOLLOW_START,
    FOLLOW_URGENCY,
};

/// Whose the range is now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Hand {
    /// Nobody moved it: it follows the price.
    #[default]
    Off,
    /// Moved by hand or by a named call and not judged yet. `price` when the
    /// move chose a price framing, not the vertical wobble of a time pan.
    Moving { price: bool },
    /// The trader left the price off screen: nothing slides until a return.
    Away,
}

/// What a price range remembers about following the last price.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct PriceFollow {
    hand: Hand,
    /// Where the trader, or a fit of his, left the price: inside an edge
    /// strip it may stay there, but go no farther.
    left_at: f64,
    /// The slide's speed, in half spans a second.
    speed: f64,
    /// The price passed the pane's edge while the view kept still: it comes
    /// back softly, not at once.
    late: bool,
    now: f64,
    /// The view keeps still until then.
    quiet_until: f64,
    moves_in: Option<f64>,
}

impl PriceFollow {
    /// The range moved by a hand or a call; `price` as in [`Hand::Moving`].
    pub(crate) fn framed(&mut self, price: bool) {
        self.hand = match self.hand {
            Hand::Away if !price => return,
            Hand::Moving { price: chose } => Hand::Moving {
                price: chose || price,
            },
            _ => Hand::Moving { price },
        };
    }

    /// Follow from here on, whatever was left before; the clock goes on.
    pub(crate) fn forget(&mut self) {
        *self = Self {
            now: self.now,
            quiet_until: self.quiet_until,
            ..Self::default()
        };
    }

    /// A fit put `price` where it stands on the range: at the extreme of its
    /// bars it may stay in the edge strip, as where the trader puts it.
    pub(crate) fn left(&mut self, range: (f64, f64), price: f64) {
        let at = place(range, price);
        self.left_at = if at.abs() <= 1.0 { at } else { 0.0 };
    }

    /// The trader did something to the view just now.
    pub(crate) fn acted(&mut self, now: f64) {
        self.speed = 0.0;
        self.quiet_until = now + FOLLOW_QUIET_SECONDS;
    }

    /// Take the host's clock, and whether the trader is `busy` on the pane;
    /// answers the seconds this frame may move by.
    pub(crate) fn tick(&mut self, now: f64, busy: bool) -> f64 {
        let dt = now - self.now;
        self.now = now;
        if busy || matches!(self.hand, Hand::Moving { .. }) {
            self.acted(now);
        }
        if dt > 0.0 {
            dt.min(FOLLOW_MAX_STEP_SECONDS)
        } else {
            0.0
        }
    }

    pub(crate) fn is_waiting(self) -> bool {
        self.now < self.quiet_until
    }

    /// Whether the trader left the price off screen, so nothing slides.
    pub(crate) fn is_away(self) -> bool {
        self.hand == Hand::Away
    }

    /// Seconds until the range next slides, `None` while no slide is due.
    pub(crate) fn moves_in(self) -> Option<f64> {
        self.moves_in
    }

    /// The shift that keeps `price` on the range `(lo, hi)`, drawn `height`
    /// points tall, after `dt` seconds.
    pub(crate) fn step(&mut self, (lo, hi): (f64, f64), price: f64, height: f32, dt: f64) -> f64 {
        self.moves_in = None;
        let at = place((lo, hi), price);
        if !at.is_finite() {
            return 0.0;
        }
        let floor = 2.0 * FOLLOW_EDGE_MIN_PT / f64::from(height.max(1.0));
        let band = 1.0 - floor.clamp(FOLLOW_EDGE, FOLLOW_EDGE_MAX);
        if let Hand::Moving { price: chose } = self.hand {
            let shown = at.abs() <= 1.0;
            self.hand = if chose && !shown {
                Hand::Away
            } else {
                Hand::Off
            };
            self.left_at = if shown { at } else { 0.0 };
        }
        if self.is_away() {
            return 0.0;
        }
        if self.left_at * at <= 0.0 {
            self.left_at = 0.0;
        } else if at.abs() < self.left_at.abs() {
            self.left_at = at;
        }
        let limit = band.max(self.left_at.abs().min(1.0 - FOLLOW_START));
        let over = (at.abs() - limit).max(0.0);
        if self.is_waiting() {
            self.late |= at.abs() > 1.0;
            self.speed = 0.0;
            self.moves_in = (over > FOLLOW_START).then_some(self.quiet_until - self.now);
            return 0.0;
        }
        if self.speed == 0.0 && over <= FOLLOW_START {
            return 0.0;
        }
        // The last of the strip the price never enters, unless it was already
        // gone when the slide could start.
        let guard = 1.0 - FOLLOW_GUARD * (1.0 - limit);
        self.late &= at.abs() > guard;
        let near = if self.late {
            0.0
        } else {
            (over / (1.0 - limit)).min(1.0)
        };
        let pull = FOLLOW_PULL * (1.0 + FOLLOW_URGENCY * near.powi(4));
        // A critically damped spring toward the limit, solved implicitly, and
        // never so fast that it would carry the price past it.
        let pulled = over.copysign(at);
        // The frame that starts a slide may follow a long idle one.
        let dt = if self.speed == 0.0 {
            dt.min(FOLLOW_FIRST_STEP_SECONDS)
        } else {
            dt
        };
        let step = pull * dt;
        let sprung = (self.speed + pull * step * pulled) / (1.0 + 2.0 * step + step * step);
        let most = pull * over / (1.0 + step);
        self.speed = sprung.clamp(-most, most);
        let mut slid = self.speed * dt;
        if !self.late && (at - slid).abs() > guard {
            slid = at - guard.copysign(at);
        }
        let settled = (at - slid).abs() - limit <= FOLLOW_START;
        if settled && self.speed.abs() < FOLLOW_SETTLED {
            self.speed = 0.0;
        } else {
            self.moves_in = Some(0.0);
        }
        slid * (hi - lo) / 2.0
    }
}

/// Where `price` stands on the range `(lo, hi)`.
fn place((lo, hi): (f64, f64), price: f64) -> f64 {
    (price - f64::midpoint(lo, hi)) / ((hi - lo) / 2.0)
}

#[cfg(test)]
#[path = "price_follow_tests.rs"]
mod price_follow_tests;
