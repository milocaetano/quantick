//! Independent presentation gains; neither value participates in grouping.
use serde::{Deserialize, Serialize};

pub const MIN_BUBBLE_DISPLAY_SCALE: f32 = 0.25;
pub const MAX_BUBBLE_DISPLAY_SCALE: f32 = 3.0;
pub const DEFAULT_BUBBLE_DISPLAY_SCALE: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubbleScaleTarget {
    Tape,
    Candle,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BubbleDisplayScale {
    pub tape: f32,
    pub candle: f32,
}

impl Default for BubbleDisplayScale {
    fn default() -> Self {
        Self {
            tape: DEFAULT_BUBBLE_DISPLAY_SCALE,
            candle: DEFAULT_BUBBLE_DISPLAY_SCALE,
        }
    }
}

impl BubbleDisplayScale {
    #[must_use]
    pub fn sanitized(self) -> Self {
        Self {
            tape: sane_bubble_display_scale(self.tape),
            candle: sane_bubble_display_scale(self.candle),
        }
    }

    #[must_use]
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    #[must_use]
    pub fn get(self, target: BubbleScaleTarget) -> f32 {
        sane_bubble_display_scale(match target {
            BubbleScaleTarget::Tape => self.tape,
            BubbleScaleTarget::Candle => self.candle,
        })
    }

    /// The gains a pane paints. The candle gain belongs to a tick chart (its
    /// setters refuse it anywhere else), so any other pane paints candle prints
    /// at the default gain even when the look carries one.
    #[must_use]
    pub fn painted(self, tick_chart: bool) -> Self {
        Self {
            candle: if tick_chart {
                self.candle
            } else {
                DEFAULT_BUBBLE_DISPLAY_SCALE
            },
            ..self
        }
    }

    pub fn set(&mut self, target: BubbleScaleTarget, scale: f32) {
        let value = sane_bubble_display_scale(scale);
        match target {
            BubbleScaleTarget::Tape => self.tape = value,
            BubbleScaleTarget::Candle => self.candle = value,
        }
    }

    /// Set `target` to `scale` only when [`admitted_bubble_display_scale`]
    /// admits it; a refused gain leaves the pair as it was. Answers whether it
    /// was admitted. Every person- or caller-driven setter goes here, never
    /// through the clamping [`Self::set`].
    pub fn try_set(&mut self, target: BubbleScaleTarget, scale: f32) -> bool {
        let admitted = admitted_bubble_display_scale(f64::from(scale));
        if let Some(value) = admitted {
            self.set(target, value);
        }
        admitted.is_some()
    }
}

#[must_use]
pub fn sane_bubble_display_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(MIN_BUBBLE_DISPLAY_SCALE, MAX_BUBBLE_DISPLAY_SCALE)
    } else {
        DEFAULT_BUBBLE_DISPLAY_SCALE
    }
}

/// The gain `scale` as the display keeps it, or `None` when it is not
/// finite or falls outside [`MIN_BUBBLE_DISPLAY_SCALE`] through
/// [`MAX_BUBBLE_DISPLAY_SCALE`]. Checked in `f64`, so a requested value just
/// outside the range never rounds into it.
#[must_use]
pub fn admitted_bubble_display_scale(scale: f64) -> Option<f32> {
    let range = f64::from(MIN_BUBBLE_DISPLAY_SCALE)..=f64::from(MAX_BUBBLE_DISPLAY_SCALE);
    (scale.is_finite() && range.contains(&scale)).then_some(scale as f32)
}

#[cfg(test)]
#[path = "bubble_display_scale_tests.rs"]
mod bubble_display_scale_tests;
