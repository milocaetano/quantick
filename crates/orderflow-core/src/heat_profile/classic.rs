//! The classic heat look.

use super::{BandRanks, HeatLook, HeatProfile};

pub(super) const LOOK: HeatLook = HeatLook {
    name: "classic",
    config_name: "classic",
    label: "Classic",
    profile: CLASSIC_HEAT_PROFILE,
};

/// The look of the README's November 2026 picture, on today's fixed scale:
/// eight steps of navy, blue, teal, green, mustard and white, two thirds of
/// the book in the blues and the largest two in a hundred white. Between two
/// steps a band is one ten-thousandth wide, so eight are seen. The four
/// darkest colours lean to the chart's ground, as quiet rows did then.
/// On white: the palette's own ramp.
const CLASSIC_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        2019, 2020, 2021, 4350, 4351, 6850, 6851, 7910, 7911, 9250, 9251, 9560, 9561, 9780, 9781,
    ]),
    once_per_level: true,
    rank_rows: true,
    ramp: Some([
        [0x0e, 0x1b, 0x3e],
        [0x0e, 0x1b, 0x3e],
        [0x0c, 0x28, 0x61],
        [0x02, 0x6f, 0xb5],
        [0x00, 0xc2, 0xc4],
        [0x3c, 0xd0, 0x78],
        [0xd0, 0xdc, 0x3c],
        [0xfa, 0x9e, 0x2c],
        [0xff, 0xfa, 0xe8],
    ]),
    lit_ramp: None,
};
