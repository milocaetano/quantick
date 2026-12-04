//! The history half of a saved arrangement's chrome: what the window's
//! [`HistorySettings`] read back from a workspace and write into one.
use quantick_sources::history_reach::HistoryReach;

use crate::HistorySettings;

impl HistorySettings {
    /// Put back what a saved arrangement says about history.
    ///
    /// The span goes through [`Self::set_span_minutes`], so a hand-edited
    /// file cannot restore one no hours target could reach, and is read before
    /// the reach because an old `span` token means it. A token this release
    /// does not know keeps the reach it had (the default at startup, the
    /// trader's pick when a bookmark opens mid-session), never a silent
    /// fallback to another: the reach decides how much a press fetches.
    pub fn restore_saved(
        &mut self,
        progressive: bool,
        span_minutes: Option<u32>,
        reach_token: Option<&str>,
        venue_lead_in: bool,
    ) {
        self.progressive_history = progressive;
        if let Some(minutes) = span_minutes {
            self.set_span_minutes(minutes);
        }
        let span = self.history_reach_span_minutes;
        if let Some(reach) =
            reach_token.and_then(|token| HistoryReach::from_legacy_span(token, span))
        {
            self.history_reach = reach;
        }
        self.venue_lead_in = venue_lead_in;
    }

    /// The span and reach token a saved arrangement carries: each only when
    /// it differs from what a file's silence restores (`seeded_span_minutes`
    /// from the config, the default reach), so a workspace holds only an
    /// opinion its owner formed.
    #[must_use]
    pub fn saved_reach(&self, seeded_span_minutes: u32) -> (Option<u32>, Option<String>) {
        let span = self.history_reach_span_minutes;
        let reach = self.history_reach;
        (
            (span != seeded_span_minutes).then_some(span),
            (reach != HistoryReach::default()).then(|| reach.token()),
        )
    }
}
