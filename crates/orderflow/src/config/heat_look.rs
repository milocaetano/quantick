//! The two choices of the book's heat, one look over one engine: its colours
//! ([`HeatColours`]) and how much the tape averages ([`HeatModel`]).

use super::HeatmapConfig;
use crate::heat_profile::{BLUISH_HEAT_PROFILE, COLOURFUL_HEAT_PROFILE, HeatProfile};
use serde::{Deserialize, Serialize};

/// The heat's colours, each a built-in [`HeatProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeatColours {
    Bluish,
    Colourful,
}

impl HeatColours {
    pub const ALL: [Self; 2] = [Self::Bluish, Self::Colourful];

    #[must_use]
    pub const fn profile(self) -> HeatProfile {
        match self {
            Self::Bluish => BLUISH_HEAT_PROFILE,
            Self::Colourful => COLOURFUL_HEAT_PROFILE,
        }
    }

    /// The colours `profile` paints; `None` for one the app config defines.
    #[must_use]
    pub fn of(profile: HeatProfile) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|colours| colours.profile() == profile)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bluish => "Bluish",
            Self::Colourful => "Colourful",
        }
    }
}

/// How the live tape shows its book. The held tape and the trail always read
/// exact levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeatModel {
    /// Every level as it stood.
    Detailed,
    /// Each level's average over time, its short reductions not drawn.
    Smoothed,
}

impl HeatModel {
    pub const ALL: [Self; 2] = [Self::Detailed, Self::Smoothed];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Detailed => "Detailed",
            Self::Smoothed => "Smoothed",
        }
    }

    /// What the model draws, in few words.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Detailed => "Detailed: every price level exactly as it stood.",
            Self::Smoothed => {
                "Smoothed: levels averaged over time on the live tape. \
                 A held tape and the candles stay detailed."
            }
        }
    }
}

impl HeatmapConfig {
    /// The colours on screen: a built-in's label, or a config-defined profile.
    #[must_use]
    pub fn heat_colours_label(&self) -> &'static str {
        HeatColours::of(self.heat_profile).map_or("From the app config", HeatColours::label)
    }

    #[must_use]
    pub fn heat_model(&self) -> HeatModel {
        if self.live_lane.depth_time_averaging {
            HeatModel::Smoothed
        } else {
            HeatModel::Detailed
        }
    }

    pub fn set_heat_model(&mut self, model: HeatModel) {
        self.live_lane.depth_time_averaging = model == HeatModel::Smoothed;
    }

    /// These settings in `other`'s heat colours, to compare the rest.
    #[must_use]
    pub fn in_colours_of(&self, other: &Self) -> Self {
        Self {
            heat_profile: other.heat_profile,
            heat_colours: other.heat_colours,
            ..self.clone()
        }
    }
}

#[cfg(test)]
#[path = "heat_look_tests.rs"]
mod heat_look_tests;
