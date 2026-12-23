//! The two choices of the book's heat, one look over one engine: its colours
//! ([`crate::heat_profile::HeatColours`]) and how much the tape averages ([`HeatModel`]).

use super::HeatmapConfig;

/// How the live tape shows its book. The held tape and the trail always read
/// exact levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeatModel {
    /// Every price level exactly as it stood.
    Detailed,
    /// Each level's average over time, its short reductions not drawn. A
    /// held tape and the candles stay detailed.
    Smoothed,
}

impl HeatmapConfig {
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
