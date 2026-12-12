//! The `QUANTICK_FAKE_LATENCY_SPLIT` harness hook and the neutral latency vocabulary.

use super::*;

// The hook lives here, with the provider whose chain it fakes, rather than in
// the feed-neutral module: resolving a hop name means knowing which names exist,
// and `FeedLatency::hop` is a borrowed string precisely so the neutral layer
// never has to. `feed::forced_latency_split` re-exports it, so the tab still
// reads one name.
/// A latency split forced by `QUANTICK_FAKE_LATENCY_SPLIT`, or `None`.
///
/// `arrival,source,transport,hop` in milliseconds and one word, e.g.
/// `18112,17980,132,bridge`. The readout it drives only exists while a real
/// venue is running slowly, which is a state no screenshot can arrange and no
/// setting reaches — so without this hook the whole cell, its hop name and its
/// hover breakdown are invisible to anything but a human waiting for a bad day.
///
/// The hop is resolved through [`LatencyHop::ALL`] rather than taken as text:
/// a name that exists is reachable here, and one that does not is refused. Two
/// things fall out of that. The port's `hop` stays a `&'static str` with no
/// string leaked to reach it, and a script cannot photograph a hop name the
/// system is incapable of producing — the bargain `QUANTICK_FOOTPRINT_STYLE`
/// already makes with `FootprintStyle::ALL`.
///
/// MetaTrader owns the names because it is the only provider that cuts its own
/// chain, so the state this hook fakes is that provider's state.
///
/// A malformed value is logged and ignored rather than silently treated as a
/// default — a typo in a validation script must not photograph the wrong state
/// and call it a pass.
#[must_use]
pub fn forced_latency_split() -> Option<FeedLatency> {
    // The hook compiles only with the `harness` feature (or under test).
    #[cfg(not(any(test, feature = "harness")))]
    return None;
    #[cfg(any(test, feature = "harness"))]
    forced_latency_split_hook()
}

#[cfg(any(test, feature = "harness"))]
pub(super) fn forced_latency_split_hook() -> Option<FeedLatency> {
    let raw = crate::hooks::captured::var("QUANTICK_FAKE_LATENCY_SPLIT")?;
    let parsed = parse_forced_latency(raw.trim());
    if parsed.is_none() {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FAKE_LATENCY_SPLIT_REJECTED",
            value = %raw,
            known_hops = ?LatencyHop::ALL.map(LatencyHop::label),
            action = "ignore",
            "expected arrival,source,transport,hop in milliseconds"
        );
    }
    parsed
}

#[cfg(any(test, feature = "harness"))]
pub(super) fn parse_forced_latency(raw: &str) -> Option<FeedLatency> {
    let mut parts = raw.split(',').map(str::trim);
    let arrival: i64 = parts.next()?.parse().ok()?;
    let source: i64 = parts.next()?.parse().ok()?;
    let transport: i64 = parts.next()?.parse().ok()?;
    let hop = match parts.next().filter(|hop| !hop.is_empty()) {
        // Named, and the name has to be one the feed can really report.
        Some(name) => Some(LatencyHop::from_label(name)?.label()),
        None => None,
    };
    if parts.next().is_some() {
        return None; // a fifth field means the script means something else
    }
    Some(FeedLatency {
        arrival_lag_ms: arrival,
        source_lag_ms: Some(source),
        // One print, so the worst of the window is that print.
        source_lag_peak_ms: Some(source),
        transport_lag_ms: Some(transport),
        hop,
        prints: 1,
    })
}

/// One bridge latency sample in the provider-neutral vocabulary the chart
/// reads.
///
/// MetaTrader's chain has four hops and no other provider's does, so what
/// crosses this boundary is the shape every provider can answer in — the two
/// halves either side of the wire, plus this provider's own name for whichever
/// hop is spending the time. The names come from [`LatencySample::dominant`],
/// so the chart never has to know what a bridge is.
pub(super) fn neutral_latency(sample: &LatencySample) -> FeedLatency {
    FeedLatency {
        arrival_lag_ms: sample.arrival_lag_ms,
        // Everything before the socket is "the source" from the chart's side:
        // whether the terminal or the bridge inside it spent the time is what
        // `hop` is for, and folding it into the number would lose the answer.
        source_lag_ms: sample.terminal_lag_ms,
        source_lag_peak_ms: sample.terminal_lag_peak_ms,
        transport_lag_ms: sample.transport_lag_ms,
        hop: sample.dominant().map(|hop| hop.label()),
        prints: sample.prints,
    }
}
