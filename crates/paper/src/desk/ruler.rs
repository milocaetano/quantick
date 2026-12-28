//! The ruler: the notches a wheel rolls through to size a bracket.
//!
//! One notch is a step in points, and the notch count is what the ticket and
//! the account both read. The default step is derived by the account; here
//! live the winding and the step a trader named for each instrument.

use crate::format::fmt_exact;
use std::collections::BTreeMap;

use quantick_engine::Side;
use rust_decimal::Decimal;

/// The smallest wheel travel that can still count as a notch: a floor against
/// trackpad jitter, not the notch itself, which is learned ([`Ruler::notch_px`]).
pub const RULER_MIN_NOTCH_PX: f32 = 1.0;

/// The furthest the ruler walks from the aim, counted in *notches* (a tick
/// bound would stop dead once a notch is worth many ticks).
pub const RULER_MAX_NOTCHES: u32 = 200;

/// The step field's width, the longest text it shows whole, and the room a
/// longer one gets beside itself.
const STEP_FIELD_PX: f32 = 52.0;
const STEP_TEXT_PX: f32 = 36.0;
const STEP_FIELD_PAD_PX: f32 = 24.0;

/// How wide the step field is for a text `text_px` long, in a row with
/// `available_px` to give: wider only for a text it would cut.
#[must_use]
pub fn step_field_px(text_px: f32, available_px: f32) -> f32 {
    if text_px <= STEP_TEXT_PX {
        return STEP_FIELD_PX;
    }
    (text_px + STEP_FIELD_PAD_PX).min(available_px)
}

/// The ruler's whole state: how far it stands, the wheel travel it has not
/// spent yet, and the step each instrument was given.
#[derive(Debug, Clone, PartialEq)]
pub struct Ruler {
    /// How many *notches* the wheel has walked the projected bracket out from
    /// the aim. Sticky across aims within a session, but not across instruments.
    pub notches: u32,
    /// What the trader typed for this instrument's step, in points. Empty
    /// follows the instrument (see [`crate::PaperAccount::derived_ruler_step`]).
    pub step_text: String,
    /// The step each instrument was last given, in points, keyed by bare symbol:
    /// the step describes price geometry, not who streams it.
    pub steps: BTreeMap<String, Decimal>,
    /// Sub-notch wheel travel not yet worth a tick (a trackpad's scroll
    /// arrives in fractions of a notch).
    pub travel_px: f32,
    /// Whether the wheel has ever been rolled over an aim this session; only the
    /// hint under the aim's label reads it, so it is said once.
    pub rolled: bool,
    /// How much travel this pointing device reports for one notch, learned
    /// from the smallest roll seen (detents vary by mouse; trackpads stream).
    pub notch_px: f32,
}

impl Default for Ruler {
    fn default() -> Self {
        Self {
            notches: 0,
            step_text: String::new(),
            steps: BTreeMap::new(),
            travel_px: 0.0,
            rolled: false,
            notch_px: f32::INFINITY,
        }
    }
}

impl Ruler {
    /// Spend this frame's wheel travel: up widens the bracket, down narrows it,
    /// and at zero the ruler is off.
    pub fn step(&mut self, scroll_y: f32) {
        // Learn this device's notch from its smallest roll, so the first roll
        // moves a tick.
        let travel = scroll_y.abs();
        if travel >= RULER_MIN_NOTCH_PX && travel < self.notch_px {
            self.notch_px = travel;
        }
        let notch = if self.notch_px.is_finite() {
            self.notch_px
        } else {
            return;
        };
        self.travel_px += scroll_y;
        let notches = (self.travel_px / notch).trunc();
        if notches == 0.0 {
            return;
        }
        self.travel_px -= notches * notch;
        let stepped = i64::from(self.notches) + notches as i64;
        self.notches = stepped.clamp(0, i64::from(RULER_MAX_NOTCHES)) as u32;
    }

    /// Put the ruler at `notches`, clamped to what the wheel can reach, and
    /// answer with where it landed: the named form of rolling the wheel.
    pub fn set_ticks(&mut self, notches: u32) -> u32 {
        self.notches = notches.min(RULER_MAX_NOTCHES);
        self.travel_px = 0.0;
        self.notches
    }

    /// Clear the ruler (`Esc`), so the next aim starts from the entry again;
    /// answers whether it was standing.
    pub fn clear(&mut self) -> bool {
        let stood = self.notches > 0;
        self.notches = 0;
        self.travel_px = 0.0;
        stood
    }

    /// How far one notch walks `symbol`'s ruler, in points: what the trader
    /// typed for it, else `derived`.
    /// A typed value is never silently corrected; its field refuses a bad one.
    #[must_use]
    pub fn step_for(&self, symbol: &str, derived: Decimal) -> Decimal {
        if let Some(step) = self.steps.get(symbol)
            && *step > Decimal::ZERO
        {
            return *step;
        }
        derived
    }

    /// Name `symbol`'s step, in points. A value that is not positive clears
    /// it, which puts the instrument back on the derived default.
    pub fn set_step(&mut self, symbol: &str, step: Option<Decimal>) {
        match step.filter(|value| *value > Decimal::ZERO) {
            Some(value) => {
                self.steps.insert(symbol.to_owned(), value);
            }
            None => {
                self.steps.remove(symbol);
            }
        }
    }

    /// The step field was edited: name `symbol`'s step from what it holds. Empty,
    /// or text that is not a positive number, puts the instrument back on its
    /// derived default.
    pub fn set_step_text(&mut self, symbol: &str) {
        let typed = self.step_text.trim();
        let step = if typed.is_empty() {
            None
        } else {
            typed.parse::<Decimal>().ok()
        };
        self.set_step(symbol, step);
    }

    /// Replace the remembered steps wholesale, from the sidecar, and show
    /// `symbol`'s in the step field.
    pub fn set_steps(&mut self, steps: BTreeMap<String, Decimal>, symbol: &str) {
        self.steps = steps;
        self.show_step_of(symbol);
    }

    /// The account moved to `symbol`: the ruler resets with the instrument (see
    /// `PaperAccount::set_symbol`), unless this is the session's first symbol
    /// (`arriving`).
    pub fn follow_symbol(&mut self, symbol: &str, arriving: bool) {
        if !arriving {
            self.notches = 0;
        }
        self.travel_px = 0.0;
        self.show_step_of(symbol);
    }

    /// Put `symbol`'s remembered step in the field, or empty it.
    fn show_step_of(&mut self, symbol: &str) {
        self.step_text = self
            .steps
            .get(symbol)
            // Read back as the saved step on the next edit: it stays exact.
            .map(|step| fmt_exact(*step))
            .unwrap_or_default();
    }

    /// The ruler's projected protection around an aimed entry, `step` points a
    /// notch: the same distance either side, so the trader reads the trade at 1:1.
    ///
    /// It answers whatever the ticket is armed with, a strategy included: the
    /// ruler is a *compass*. `None` only at zero, and for a stop that would fall
    /// through zero on a cheap instrument.
    #[must_use]
    pub fn levels(
        &self,
        side: Side,
        price: Decimal,
        step: Decimal,
    ) -> (Option<Decimal>, Option<Decimal>) {
        if self.notches == 0 {
            return (None, None);
        }
        let distance = step.saturating_mul(Decimal::from(self.notches));
        let (stop, target) = match side {
            Side::Buy => (
                price.saturating_sub(distance),
                price.saturating_add(distance),
            ),
            Side::Sell => (
                price.saturating_add(distance),
                price.saturating_sub(distance),
            ),
        };
        if stop <= Decimal::ZERO || target <= Decimal::ZERO {
            return (None, None);
        }
        (Some(stop), Some(target))
    }
}
