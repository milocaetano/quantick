//! A union of execution sources; overlapping shortcuts never duplicate trades.
use super::SourceFilter;
use quantick_sim::history::SessionSource;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceSelection(u8);

impl From<SourceFilter> for SourceSelection {
    fn from(source: SourceFilter) -> Self {
        Self(match source {
            SourceFilter::Broker => 1,
            SourceFilter::Real => 2,
            SourceFilter::Replay => 4,
            SourceFilter::Simulator => 6,
            SourceFilter::All => 7,
        })
    }
}

impl SourceSelection {
    pub fn contains(self, source: SourceFilter) -> bool {
        let mask = Self::from(source).0;
        self.0 & mask == mask
    }

    pub fn union(self, source: SourceFilter) -> Self {
        Self(self.0 | Self::from(source).0)
    }

    pub fn toggled(self, source: SourceFilter) -> Self {
        if self.contains(source) {
            Self(self.0 & !Self::from(source).0)
        } else {
            self.union(source)
        }
    }

    /// The execution origins selected, one filter each.
    pub fn parts(self) -> impl Iterator<Item = SourceFilter> {
        [
            SourceFilter::Broker,
            SourceFilter::Real,
            SourceFilter::Replay,
        ]
        .into_iter()
        .filter(move |filter| self.contains(*filter))
    }

    /// The one filter that names this selection, where one does.
    pub fn single(self) -> Option<SourceFilter> {
        SourceFilter::PILLS
            .into_iter()
            .find(|filter| Self::from(*filter) == self)
    }

    pub fn admits(self, source: Option<SessionSource>) -> bool {
        self.parts().any(|filter| filter.admits(source))
    }

    pub fn label(self) -> &'static str {
        match self.0 {
            0 => "No sources selected",
            1 => "Broker",
            2 => "Sim live",
            3 => "Broker + Sim live",
            4 => "Replay",
            5 => "Broker + Replay",
            6 => "Simulator",
            _ => "All sources",
        }
    }
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod sources_tests;
