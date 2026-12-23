//! The bluish heat look.

use super::{BandRanks, HeatLook, HeatProfile};

pub(super) const LOOK: HeatLook = HeatLook {
    name: "bluish",
    config_name: "calm",
    label: "Bluish",
    profile: BLUISH_HEAT_PROFILE,
};

/// The bluish look, every asset's until it picks another; tuned on a deep
/// venue whose tape rows group several levels (BTC: about six at the default
/// zoom): nine levels in ten in the two bands nearest the ground, the next one in forty in the dim blues (3-5), the
/// largest two and a half in a hundred lit (6-16) and the largest one in
/// two hundred at the cream top (15-16), on a navy-to-cream ramp. On the
/// real BTCUSDT book a tape of six-level rows reads about three fifths dark,
/// an eighth lit and a fiftieth white. On white: pale blue to a navy wall.
pub const BLUISH_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        6000, 9000, 9350, 9550, 9750, 9800, 9840, 9870, 9890, 9910, 9920, 9935, 9945, 9950, 9975,
    ]),
    once_per_level: true,
    rank_rows: true,
    ramp: Some([
        [0x15, 0x11, 0x42],
        [0x20, 0x2a, 0x65],
        [0x15, 0x49, 0x88],
        [0x0a, 0x6c, 0x97],
        [0x05, 0x8e, 0xa2],
        [0x03, 0xb3, 0xa5],
        [0x6f, 0xd0, 0x95],
        [0xca, 0xe1, 0x99],
        [0xff, 0xf4, 0xdb],
    ]),
    lit_ramp: Some([
        [0xff, 0xff, 0xff],
        [0xe8, 0xf0, 0xfa],
        [0xd5, 0xe6, 0xf6],
        [0xb3, 0xd2, 0xee],
        [0x86, 0xb4, 0xde],
        [0x57, 0x90, 0xc8],
        [0x2f, 0x66, 0xa8],
        [0x17, 0x3f, 0x7c],
        [0x08, 0x1c, 0x45],
    ]),
};
