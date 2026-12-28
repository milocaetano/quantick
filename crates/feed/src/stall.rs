//! The `QUANTICK_FEED_STALL` hook: which stall the chart is forced to show.

use quantick_sources::stall::ForcedStall;

/// Read the hook, once. Unset or unrecognized means no forced stall: a
/// typo must leave the real judgement running rather than pick a shape.
#[must_use]
///
/// The hook compiles only with the `harness` feature (or under test); a
/// default build has no forced stall to read and answers `None`.
pub fn forced_from_env() -> Option<ForcedStall> {
    #[cfg(any(test, feature = "harness"))]
    {
        match crate::hooks::captured::var("QUANTICK_FEED_STALL")?.as_str() {
            "connecting" => Some(ForcedStall::FirstConnect),
            "reconnecting" => Some(ForcedStall::Reconnect),
            "silent" => Some(ForcedStall::Silent),
            _ => None,
        }
    }
    #[cfg(not(any(test, feature = "harness")))]
    None
}

#[cfg(any(test, feature = "harness"))]
quantick_operability::declare_hooks![
    /// `=connecting|reconnecting|silent`: a **stalled feed**, and so the status word: `offline` for
    /// `connecting` and `reconnecting`, `quiet` for `silent`. On a chart with no bars the overlay
    /// says it in words. One value per branch of `sources::stall::assess`: `connecting` a first
    /// connection that never landed, `reconnecting` a transport that dropped and has not come back,
    /// `silent` a socket that stayed open while the terminal behind it stopped sending. Without it
    /// these surfaces take tens of seconds of a genuinely failing feed to reach. It **forges no
    /// measurement**: the feed keeps running, `tape_age_ms` and the connection state are untouched,
    /// and the words are the real judgement's. An unrecognized value is ignored and the real
    /// judgement stands, never a silently chosen shape. Pair with `QUANTICK_LAYOUT=time+flow` and
    /// `QUANTICK_VENUE_HISTORY_DEMO=1` for the split the controls were designed against: a time
    /// pane full of the venue's candles beside a flow pane with nothing in it. The corner speaks
    /// for the window, so it appears once whatever the layout; the muted line lands on the empty
    /// pane alone
    "QUANTICK_FEED_STALL"
];
