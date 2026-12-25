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
quantick_operability::declare_hooks!["QUANTICK_FEED_STALL"];
