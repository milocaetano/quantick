//! Screen-independent geometry of a factual liquidity-reduction marker.

#[derive(Debug, Clone, Copy)]
pub struct EventBand {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

impl EventBand {
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn center_y(self) -> f32 {
        (self.top + self.bottom) / 2.0
    }
}

pub fn marker_band(band: EventBand, reduction: f32, full: bool) -> EventBand {
    if full {
        return band;
    }
    let fraction = if reduction.is_finite() {
        reduction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let height = (band.height() * (0.30 + 0.70 * fraction)).max(1.5);
    let center = band.center_y();
    EventBand {
        x: band.x,
        top: center - height / 2.0,
        bottom: center + height / 2.0,
    }
}

#[cfg(test)]
#[path = "reduction_band_tests.rs"]
mod reduction_band_tests;
