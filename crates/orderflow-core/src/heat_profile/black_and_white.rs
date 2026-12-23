//! The black-and-white heat look.

use super::{BandRanks, HeatLook, HeatProfile};

pub(super) const LOOK: HeatLook = HeatLook {
    name: "black_and_white",
    config_name: "black_and_white",
    label: "Black and white",
    profile: BLACK_AND_WHITE_HEAT_PROFILE,
};

/// Greys that lean blue, made for the white ground: small levels almost
/// paper, the largest one in a hundred dark slate. Rows are ranked among
/// rows, so a wide zoom still shows its walls. On dark: slate up to near
/// white.
const BLACK_AND_WHITE_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        5500, 7500, 8300, 8800, 9100, 9300, 9450, 9550, 9650, 9720, 9780, 9830, 9870, 9910, 9950,
    ]),
    once_per_level: true,
    rank_rows: true,
    ramp: Some([
        [0x33, 0x43, 0x4c],
        [0x36, 0x46, 0x4f],
        [0x3c, 0x4e, 0x58],
        [0x47, 0x5d, 0x67],
        [0x54, 0x70, 0x7a],
        [0x6c, 0x88, 0x93],
        [0x8c, 0x9c, 0xa3],
        [0xb2, 0xb9, 0xbd],
        [0xe6, 0xea, 0xec],
    ]),
    lit_ramp: Some([
        [0xff, 0xff, 0xff],
        [0xf7, 0xfa, 0xfb],
        [0xea, 0xf0, 0xf3],
        [0xcf, 0xdb, 0xe1],
        [0xa9, 0xbc, 0xc6],
        [0x7c, 0x94, 0xa1],
        [0x50, 0x6a, 0x78],
        [0x30, 0x48, 0x55],
        [0x1b, 0x2b, 0x35],
    ]),
};
