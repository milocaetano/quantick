//! The colour half of a heat profile: how its own ramp paints a band. The
//! profile's band cuts are capture data; the ramp is read only by the view.

use quantick_appearance::orderflow::LEGACY_RAMP_STOPS;

use crate::heat_profile::HeatProfile;

/// One whole intensity in the units [`LEGACY_RAMP_STOPS`] counts.
const STOP_UNIT: f32 = 1_000.0;

/// How a heat profile's own ramp paints.
pub trait HeatRamp {
    /// Whether the profile paints its own ramp rather than the palette's.
    fn owns_ramp(&self) -> bool;
    /// The colour at `intensity` on the profile's own ramp, laid on the
    /// legacy ramp stops; `None` when it paints the palette's.
    fn ramp_rgb(&self, intensity: f32) -> Option<[u8; 3]>;
}

impl HeatRamp for HeatProfile {
    fn owns_ramp(&self) -> bool {
        self.ramp.is_some()
    }

    fn ramp_rgb(&self, intensity: f32) -> Option<[u8; 3]> {
        let ramp = self.ramp?;
        let t = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let at = |index: usize| f32::from(LEGACY_RAMP_STOPS[index]) / STOP_UNIT;
        let upper = (1..ramp.len())
            .find(|index| t <= at(*index))
            .unwrap_or(ramp.len() - 1);
        let (from, to) = (at(upper - 1), at(upper));
        let amount = ((t - from) / (to - from).max(f32::EPSILON)).clamp(0.0, 1.0);
        let mix = |low: u8, high: u8| {
            (f32::from(low) + (f32::from(high) - f32::from(low)) * amount).round() as u8
        };
        let [low, high] = [ramp[upper - 1], ramp[upper]];
        Some([
            mix(low[0], high[0]),
            mix(low[1], high[1]),
            mix(low[2], high[2]),
        ])
    }
}
