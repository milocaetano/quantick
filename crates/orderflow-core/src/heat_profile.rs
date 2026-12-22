//! Heat profiles: how an asset's resting book is read into the ramp's sixteen
//! bands, and the ramp it paints them in. A profile is data. An asset picks
//! one by name in the app config (`symbol_heat_profiles`), which may also
//! define profiles of its own (`[heat_profiles.<name>]`), so no symbol or
//! venue in code decides how a book looks. Neither half depends on the zoom:
//! a band reads its largest level's rank, whatever the display grouping
//! ([`HeatScale::band`](crate::history::HeatScale::band)).

/// One whole rank in the units [`BandRanks`] counts: ten-thousandths.
const RANK_UNIT: f64 = 10_000.0;

/// Why a set of band cuts is refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BandRanksError {
    /// A cut is not a share strictly between 0 and 1.
    OutOfRange { band: usize, share: f64 },
    /// A cut is not above the one before it, read to a ten-thousandth.
    NotRising { band: usize },
}

impl std::fmt::Display for BandRanksError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfRange { band, share } => {
                write!(f, "band cut {band} is {share}, not between 0 and 1")
            }
            Self::NotRising { band } => {
                write!(f, "band cut {band} is not above band cut {}", band - 1)
            }
        }
    }
}

impl std::error::Error for BandRanksError {}

/// The share of the book's levels at or under each band's largest size, for
/// bands 1 to 15 of the ramp's 16, in ten-thousandths and rising.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BandRanks([u16; 15]);

impl BandRanks {
    /// Cuts at `shares`, each between 0 and 1 and each above the one before,
    /// read to a ten-thousandth.
    pub fn new(shares: [f64; 15]) -> Result<Self, BandRanksError> {
        let mut ranks = [0_u16; 15];
        for (index, (rank, share)) in ranks.iter_mut().zip(shares).enumerate() {
            if !(share.is_finite() && share > 0.0 && share < 1.0) {
                return Err(BandRanksError::OutOfRange {
                    band: index + 1,
                    share,
                });
            }
            // Under one, so the rounded value fits.
            *rank = (share * RANK_UNIT).round() as u16;
        }
        if let Some(index) = ranks.windows(2).position(|pair| pair[0] >= pair[1]) {
            return Err(BandRanksError::NotRising { band: index + 2 });
        }
        Ok(Self(ranks))
    }

    /// Each cut as a share from 0 to 1, band 1's first.
    pub fn shares(self) -> impl Iterator<Item = f64> {
        self.0.into_iter().map(|rank| f64::from(rank) / RANK_UNIT)
    }

    /// Band `index + 1`'s cut as a share from 0 to 1.
    #[must_use]
    pub fn share(self, index: usize) -> f64 {
        f64::from(self.0[index]) / RANK_UNIT
    }
}

/// How one asset's book reads as heat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeatProfile {
    /// Where the band cuts sit among the book's levels.
    pub band_ranks: BandRanks,
    /// Whether the scale counts a level once per price and size rather than
    /// once per run. With high cuts the top bands sit on a handful of levels,
    /// and counted per run a shallow book's wall that blinks in and out would
    /// hold a share of the sample that moves with its blinks.
    pub once_per_level: bool,
    /// Whether a display row grouping several levels is ranked among rows of
    /// as many levels rather than as its largest level alone. The largest of
    /// many levels is almost always a large level, so read alone a dense
    /// book's wide rows would nearly all sit in the top bands at a wide zoom;
    /// ranked among rows, the share lit holds at every zoom. A level's colour
    /// still never changes with time, and one level a row reads as itself.
    pub rank_rows: bool,
    /// The nine ramp colours at the legacy ramp stops; `None` paints the
    /// palette's own ramp.
    pub ramp: Option<[[u8; 3]; 9]>,
    /// The same for a white ground, ground colour first and darker as size
    /// grows; `None` paints the lit palette's own ramp there.
    pub lit_ramp: Option<[[u8; 3]; 9]>,
}

/// The colourful look: about two thirds of the book in the blue half (bands 1-9), a fifth in the green
/// (10-11), a tenth in the yellow and orange (12-14), and the largest two in
/// a hundred at the white top (15-16), on the palette's own ramp.
/// On white: teal, green, orange, then a dark red wall.
pub const COLOURFUL_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        700, 1400, 2200, 2900, 3600, 4300, 5100, 5800, 6500, 7600, 8600, 9100, 9500, 9800, 9950,
    ]),
    once_per_level: false,
    rank_rows: false,
    ramp: None,
    lit_ramp: Some([
        [0xff, 0xff, 0xff],
        [0xe6, 0xf5, 0xf1],
        [0xc8, 0xe8, 0xe2],
        [0x93, 0xd3, 0xcf],
        [0x55, 0xb8, 0x8a],
        [0x9a, 0xa8, 0x1e],
        [0xe0, 0x7b, 0x12],
        [0xc2, 0x3a, 0x1e],
        [0x6d, 0x0f, 0x1f],
    ]),
};

/// The bluish look, every asset's until it picks another; tuned on a deep
/// venue whose tape rows group several levels (BTC: about six at the default
/// zoom): nine levels in ten in the two bands
/// nearest the ground, the next one in forty in the dim blues (3-5), the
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

/// The profiles every config may name without defining them. Files in use
/// hold these names: `default` was named when the colourful look was one.
pub const BUILT_IN_HEAT_PROFILES: [(&str, HeatProfile); 2] = [
    ("default", COLOURFUL_HEAT_PROFILE),
    ("calm", BLUISH_HEAT_PROFILE),
];

impl Default for HeatProfile {
    fn default() -> Self {
        BLUISH_HEAT_PROFILE
    }
}

impl HeatProfile {
    /// The built-in profile called `name`, if there is one.
    #[must_use]
    pub fn built_in(name: &str) -> Option<Self> {
        BUILT_IN_HEAT_PROFILES
            .into_iter()
            .find_map(|(built_in, profile)| (built_in == name).then_some(profile))
    }
}

#[cfg(test)]
#[path = "heat_profile_tests.rs"]
mod tests;
