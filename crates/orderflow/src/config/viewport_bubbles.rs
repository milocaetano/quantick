//! Optional presentation calibration, independent of factual group construction.
use serde::{Deserialize, Serialize};

/// Camera density at which visible-relative bubbles approach their drawing envelope.
/// X units are bars on candles and milliseconds on the native Tape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportBubbleScale {
    pub x_units_per_pixel: f64,
    pub price_units_per_pixel: f64,
}

impl ViewportBubbleScale {
    #[must_use]
    pub fn sanitized(self) -> Option<Self> {
        [self.x_units_per_pixel, self.price_units_per_pixel]
            .into_iter()
            .all(|value| value.is_finite() && value > 0.0)
            .then_some(self)
    }

    /// A common, reversible presentation factor, continuous in either axis. No
    /// remembered camera, grouping scale or elapsed time enters this rule.
    #[must_use]
    pub fn radius_gain(self, px_per_x: f64, px_per_price: f64) -> f32 {
        if self.sanitized().is_none()
            || ![px_per_x, px_per_price]
                .into_iter()
                .all(|value| value.is_finite() && value >= 0.0)
        {
            return 1.0;
        }
        if px_per_x == 0.0 || px_per_price == 0.0 {
            return 0.0;
        }
        let density =
            (px_per_x * self.x_units_per_pixel) * (px_per_price * self.price_units_per_pixel);
        // The reciprocal form also handles overflowing positive densities.
        (1.0 / (1.0 + 1.0 / density)).sqrt().sqrt() as f32
    }

    #[must_use]
    pub fn fingerprint(self) -> [u64; 2] {
        [
            self.x_units_per_pixel.to_bits(),
            self.price_units_per_pixel.to_bits(),
        ]
    }
}

#[cfg(test)]
#[path = "viewport_bubbles_tests.rs"]
mod viewport_bubbles_tests;
