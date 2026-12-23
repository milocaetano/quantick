//! The colourful heat look.

use super::{BandRanks, HeatLook, HeatProfile};

pub(super) const LOOK: HeatLook = HeatLook {
    name: "colourful",
    config_name: "default",
    label: "Colourful",
    profile: COLOURFUL_HEAT_PROFILE,
};

/// The colourful look: about two thirds of the book in the blue half (bands
/// 1-9), a fifth in the green (10-11), a tenth in the yellow and orange (12-14), and the largest two in
/// a hundred at the white top (15-16), on the palette's own ramp
/// on dark and on white alike.
pub const COLOURFUL_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        700, 1400, 2200, 2900, 3600, 4300, 5100, 5800, 6500, 7600, 8600, 9100, 9500, 9800, 9950,
    ]),
    once_per_level: false,
    rank_rows: false,
    ramp: None,
    lit_ramp: None,
};
