//! Heat profiles: how an asset's resting book is read into the ramp's sixteen
//! bands, and the ramp it paints them in. A profile is data. An asset picks
//! one by name in the app config (`symbol_heat_profiles`), which may also
//! define profiles of its own (`[heat_profiles.<name>]`), so no symbol or
//! venue in code decides how a book looks. Neither half depends on the zoom:
//! a band reads its largest level's rank, whatever the display grouping
//! ([`HeatScale::band`](crate::history::HeatScale::band)).

mod black_and_white;
mod bluish;
mod classic;

pub use bluish::BLUISH_HEAT_PROFILE;

use serde::{Deserialize, Serialize};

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

/// One heat look the settings offer, a file each.
#[derive(Debug, Clone, Copy)]
struct HeatLook {
    /// What a saved asset and the control plane call it.
    name: &'static str,
    /// What `symbol_heat_profiles` calls it, as files in use do.
    config_name: &'static str,
    label: &'static str,
    profile: HeatProfile,
}

/// The heat's colours an asset may choose. A look leaves with its file and
/// its names in this one: a saved choice or a config naming it then reads as none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "&'static str", try_from = "String")]
pub enum HeatColours {
    #[default]
    Bluish,
    Classic,
    BlackAndWhite,
}

impl HeatColours {
    pub const ALL: &[Self] = &[Self::Bluish, Self::Classic, Self::BlackAndWhite];

    const fn look(self) -> HeatLook {
        match self {
            Self::Bluish => bluish::LOOK,
            Self::Classic => classic::LOOK,
            Self::BlackAndWhite => black_and_white::LOOK,
        }
    }

    #[must_use]
    pub const fn profile(self) -> HeatProfile {
        self.look().profile
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        self.look().label
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        self.look().name
    }

    #[must_use]
    pub const fn config_name(self) -> &'static str {
        self.look().config_name
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|look| look.name() == name)
    }

    /// The colours `profile` paints; `None` for one the app config defines.
    #[must_use]
    pub fn of(profile: HeatProfile) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|look| look.profile() == profile)
    }
}

impl From<HeatColours> for &'static str {
    fn from(colours: HeatColours) -> Self {
        colours.name()
    }
}

/// The name asked for is none of the [`HeatColours`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownHeatColours(pub String);

impl std::fmt::Display for UnknownHeatColours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no heat colours are called '{}'", self.0)
    }
}

impl std::error::Error for UnknownHeatColours {}

impl TryFrom<String> for HeatColours {
    type Error = UnknownHeatColours;

    fn try_from(name: String) -> Result<Self, UnknownHeatColours> {
        Self::named(&name).ok_or(UnknownHeatColours(name))
    }
}

impl Default for HeatProfile {
    fn default() -> Self {
        HeatColours::default().profile()
    }
}

/// A profile as a config defines one, for tests: plain cuts on the palette's
/// own ramp, each row reading its largest level alone.
#[cfg(any(test, feature = "test-support"))]
pub const OWN_RAMP_HEAT_PROFILE: HeatProfile = HeatProfile {
    band_ranks: BandRanks([
        700, 1400, 2200, 2900, 3600, 4300, 5100, 5800, 6500, 7600, 8600, 9100, 9500, 9800, 9950,
    ]),
    once_per_level: false,
    rank_rows: false,
    ramp: None,
    lit_ramp: None,
};

impl HeatProfile {
    /// The built-in profile a config calls `name`, if there is one.
    #[must_use]
    pub fn built_in(name: &str) -> Option<Self> {
        HeatColours::ALL
            .iter()
            .find(|look| look.config_name() == name)
            .map(|look| look.profile())
    }
}

#[cfg(test)]
#[path = "heat_profile_tests.rs"]
mod tests;
