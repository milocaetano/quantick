//! Settled venue-prefix storage and deterministic replacement admission.
use quantick_chart_interaction::pane_history::{HistoryState, PrefixChange, PrefixIdentity};
use quantick_engine::Bar;
#[derive(Default)]
pub struct VenueHistory(Vec<Bar>);
impl VenueHistory {
    pub fn as_slice(&self) -> &[Bar] {
        &self.0
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn install(
        &mut self,
        bars: Vec<Bar>,
        history: &mut HistoryState,
        lead_changed: bool,
    ) -> PrefixChange {
        let change = history.prefix_change(identity(&self.0), identity(&bars), lead_changed);
        if matches!(change, PrefixChange::Replace { .. }) {
            self.0 = bars;
        }
        change
    }
}
impl std::ops::Deref for VenueHistory {
    type Target = [Bar];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl FromIterator<Bar> for VenueHistory {
    fn from_iter<T: IntoIterator<Item = Bar>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}
fn identity(bars: &[Bar]) -> PrefixIdentity {
    PrefixIdentity {
        count: bars.len(),
        first: bars.first().map(|bar| bar.open_time),
        last: bars.last().map(|bar| bar.open_time),
    }
}

#[cfg(test)]
#[path = "venue_history_tests.rs"]
mod venue_history_tests;
