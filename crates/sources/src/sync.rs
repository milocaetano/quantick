//! Whether the chart is close enough to its feed for a new entry, and the
//! words a paused entry is refused in.
//!
//! A trader sizes an entry from the tape on screen. When that tape is late —
//! the link down or still trying, prints arriving past the latency limit, or
//! nothing new for longer than the tape-age limit — the chart is showing a
//! market that has moved on, and an order sent from it is sent blind. So the
//! tab's paper desk pauses new entries while this judgement holds, on the
//! simulator and on a broker route alike; what only reduces a position
//! never pauses.
//!
//! Beside [`crate::stall`], and like it a pure function told everything: the
//! caller reads the clock and the chart's link, the decision reads neither.
//! The latency it judges is the one the tape cell calls latency
//! ([`FeedLatency::measured_ms`]); a clock difference never pauses anything.
//!
//! The words sit beside the judgement because the tab's paper desk
//! (`quantick_session`) refuses entries on them and the control plane
//! reports them, and neither may name the feed host.

use quantick_operability::drain_time::DrainTimeSummary;
use serde::Deserialize;

use crate::error::SourceError;
use crate::feed_event::FeedNotice;
use crate::timing::FeedLatency;

/// Arrival latency, in milliseconds, at which new entries pause by default.
pub const DEFAULT_MAX_LATENCY_MS: i64 = 500;
/// Tape age, in milliseconds, at which new entries pause by default.
pub const DEFAULT_MAX_TAPE_AGE_MS: i64 = 5_000;

/// How far behind its feed a chart may fall before new entries pause: a
/// `[[feeds]]` entry's `sync` table. Each limit is reached at, not past.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SyncLimits {
    /// The provider's measured arrival latency.
    pub max_latency_ms: i64,
    /// Wall clock minus when the newest print or book event arrived here.
    pub max_tape_age_ms: i64,
    /// How long the transport may be connecting or reconnecting before
    /// entries pause; zero pauses at once. An offline link always pauses.
    pub max_connecting_ms: i64,
}

impl Default for SyncLimits {
    fn default() -> Self {
        Self {
            max_latency_ms: DEFAULT_MAX_LATENCY_MS,
            max_tape_age_ms: DEFAULT_MAX_TAPE_AGE_MS,
            max_connecting_ms: 0,
        }
    }
}

impl SyncLimits {
    /// Refuse a limit no reading could stay under.
    ///
    /// # Errors
    ///
    /// The offending key, in the config's own words.
    pub fn validate(&self, feed_id: &str) -> Result<(), SourceError> {
        for (key, value) in [
            ("max_latency_ms", self.max_latency_ms),
            ("max_tape_age_ms", self.max_tape_age_ms),
        ] {
            if value < 1 {
                return Err(SourceError::invalid(format!(
                    "feed '{feed_id}' sets sync.{key} to {value} - a limit under 1 ms \
                     would pause every entry"
                )));
            }
        }
        if self.max_connecting_ms < 0 {
            return Err(SourceError::invalid(format!(
                "feed '{feed_id}' sets sync.max_connecting_ms to {} - a wait cannot be negative",
                self.max_connecting_ms
            )));
        }
        Ok(())
    }
}

/// The chart's link to the feed, in the three words the gate reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// Connected: live or quiet.
    Up,
    /// The transport is trying.
    Attempting,
    /// The chart's stall judgement fired and latched.
    Offline,
}

impl LinkState {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Attempting => "attempting",
            Self::Offline => "offline",
        }
    }
}

/// Which reading paused entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncReading {
    Link,
    Latency,
    TapeAge,
}

impl SyncReading {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Latency => "latency",
            Self::TapeAge => "tape_age",
        }
    }
}

/// Why new entries are paused: the reading that tripped first and every
/// reading beside it, as measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desync {
    pub reading: SyncReading,
    pub link: LinkState,
    /// The provider's measured arrival latency; `None` without a split.
    pub latency_ms: Option<i64>,
    /// The provider's name for the hop that owns most of it.
    pub latency_hop: Option<&'static str>,
    /// Whether the prints were already late when the source handed them over
    /// (`FeedLatency::late_at_source`).
    pub latency_at_source: bool,
    pub tape_age_ms: Option<i64>,
    pub limits: SyncLimits,
    /// What the feed's own notice says, when it says anything.
    pub notice: Option<String>,
}

impl Desync {
    /// Whether the pause offers its own Reconnect beside the tape: only on a
    /// link that is up, late or stale. A link that is down already has the
    /// status word's and the overlay's, and an attempt shows no control.
    /// Nor for latency the source owns: a new connection reads the same late
    /// source, and on 2026-11-27 pressing it was the trader's only answer to a
    /// MetaTrader 30 s behind.
    #[must_use]
    pub fn offers_reconnect(&self) -> bool {
        self.link == LinkState::Up
            && !(self.reading == SyncReading::Latency && self.latency_at_source)
    }

    /// The refusal a paused entry answers with: the cause, then what still
    /// works and where the way out is.
    #[must_use]
    pub fn sentence(&self) -> String {
        let cause = match self.reading {
            SyncReading::Link if self.link == LinkState::Offline => {
                "the feed is offline".to_owned()
            }
            SyncReading::Link => "the feed is not connected".to_owned(),
            SyncReading::Latency => {
                let hop = self
                    .latency_hop
                    .map(|hop| format!(", most of it in {hop}"))
                    .unwrap_or_default();
                format!(
                    "prints arrive {} late (limit {}){hop}",
                    spoken(self.latency_ms.unwrap_or_default()),
                    spoken(self.limits.max_latency_ms)
                )
            }
            SyncReading::TapeAge => format!(
                "nothing new has arrived for {} (limit {})",
                spoken(self.tape_age_ms.unwrap_or_default()),
                spoken(self.limits.max_tape_age_ms)
            ),
        };
        let notice = self
            .notice
            .as_deref()
            .map(|notice| format!(" - {notice}"))
            .unwrap_or_default();
        let way_out = if self.offers_reconnect() {
            "; Reconnect sits beside the tape"
        } else {
            ""
        };
        format!(
            "new entries paused, the chart is out of sync with the feed: {cause}{notice}. \
             Orders that only reduce the position still go{way_out}"
        )
    }
}

/// Why an armed strategy's entry is refused while entries pause: a fixed
/// word, as every other strategy refusal is.
pub const STRATEGY_ENTRY_PAUSED: &str =
    "new entries paused, the chart is out of sync with the feed";

/// Milliseconds under a second, else seconds to one decimal.
fn spoken(ms: i64) -> String {
    if ms.abs() < 1_000 {
        format!("{ms} ms")
    } else {
        format!("{}.{} s", ms / 1_000, (ms % 1_000).abs() / 100)
    }
}

/// Everything the judgement reads, gathered by the caller.
#[derive(Debug, Clone, Copy)]
pub struct SyncInput<'a> {
    /// A recording plays, or the source has no transport: nothing to be
    /// behind of, so never paused.
    pub replaying: bool,
    pub link: LinkState,
    /// How long the transport has been in its current state.
    pub link_for_ms: i64,
    /// The provider's latency split, when it cuts one.
    pub latency: Option<FeedLatency>,
    /// Wall clock minus when the newest print or book event arrived here, by
    /// the local clock; `None` before any.
    pub tape_age_ms: Option<i64>,
    pub notice: &'a FeedNotice,
    pub limits: SyncLimits,
}

/// Why new entries pause, or `None` while the chart keeps up. The link
/// outranks latency, and latency the tape's age: the first reading that
/// trips is the one the refusal names.
#[must_use]
pub fn assess(input: &SyncInput<'_>) -> Option<Desync> {
    if input.replaying {
        return None;
    }
    let limits = input.limits;
    let latency_ms = input.latency.as_ref().and_then(FeedLatency::measured_ms);
    let link_down = match input.link {
        LinkState::Up => false,
        LinkState::Attempting => input.link_for_ms >= limits.max_connecting_ms,
        LinkState::Offline => true,
    };
    let reading = if link_down {
        SyncReading::Link
    } else if latency_ms.is_some_and(|ms| ms >= limits.max_latency_ms) {
        SyncReading::Latency
    } else if input
        .tape_age_ms
        .is_some_and(|ms| ms >= limits.max_tape_age_ms)
    {
        SyncReading::TapeAge
    } else {
        return None;
    };
    Some(Desync {
        reading,
        link: input.link,
        latency_ms,
        latency_hop: input.latency.and_then(|split| split.hop),
        latency_at_source: input
            .latency
            .as_ref()
            .is_some_and(FeedLatency::late_at_source),
        tape_age_ms: input.tape_age_ms,
        limits,
        notice: headline(input.notice).map(str::to_owned),
    })
}

fn headline(notice: &FeedNotice) -> Option<&str> {
    match notice {
        FeedNotice::Reconnecting { headline }
        | FeedNotice::Working { headline }
        | FeedNotice::Attention { headline, .. } => Some(headline),
        FeedNotice::Connected | FeedNotice::Clear => None,
    }
}

/// How long the pause of a feed's first connect may run before the log says
/// so: every launch starts with one, and the stall judgement's own budget is
/// where a first connect stops being progress.
pub const FIRST_CONNECT_QUIET_MS: i64 = crate::stall::FIRST_CONNECT_BUDGET_MS;

/// When entries paused, so leaving can say for how long, and whether the log
/// has said it paused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncWatch {
    since_ms: Option<i64>,
    logged: bool,
}

/// An edge of the pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncChange {
    Entered,
    Left { paused_ms: i64 },
}

impl SyncWatch {
    /// Take this observation; an edge for the log when the pause began or
    /// ended. A pause on a `first_connect` — a feed that has never been up —
    /// is said only once it outlasts [`FIRST_CONNECT_QUIET_MS`] or turns into
    /// another cause, and its end only if its start was said.
    pub fn step(&mut self, paused: bool, first_connect: bool, now_ms: i64) -> Option<SyncChange> {
        match (self.since_ms, paused) {
            (None, true) => {
                self.since_ms = Some(now_ms);
                self.logged = !first_connect;
                self.logged.then_some(SyncChange::Entered)
            }
            (Some(since), true) if !self.logged => {
                let outlasted = now_ms.saturating_sub(since) >= FIRST_CONNECT_QUIET_MS;
                self.logged = !first_connect || outlasted;
                self.logged.then_some(SyncChange::Entered)
            }
            (Some(since), false) => {
                self.since_ms = None;
                let paused_ms = now_ms.saturating_sub(since).max(0);
                std::mem::take(&mut self.logged).then_some(SyncChange::Left { paused_ms })
            }
            _ => None,
        }
    }
}

/// Say an edge of the pause in the log: every cause field and the drain time
/// on the way in, how long it held on the way out.
pub fn log_change(
    change: SyncChange,
    desync: Option<&Desync>,
    symbol: &str,
    drain_time: Option<DrainTimeSummary>,
) {
    match (change, desync) {
        (SyncChange::Entered, Some(desync)) => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_DESYNC_ENTERED",
            symbol,
            reading = desync.reading.word(),
            link = desync.link.word(),
            latency_ms = desync.latency_ms,
            latency_hop = desync.latency_hop,
            tape_age_ms = desync.tape_age_ms,
            max_latency_ms = desync.limits.max_latency_ms,
            max_tape_age_ms = desync.limits.max_tape_age_ms,
            notice = desync.notice.as_deref(),
            drain_time_p50_ms = drain_time.map(|span| span.p50_ms),
            drain_time_p99_ms = drain_time.map(|span| span.p99_ms),
            drain_time_max_ms = drain_time.map(|span| span.max_ms),
            drain_time_samples = drain_time.map(|span| span.samples),
            action = "pause_new_entries",
            "the chart is out of sync with its feed"
        ),
        (SyncChange::Left { paused_ms }, _) => tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_DESYNC_LEFT",
            symbol,
            paused_ms,
            action = "resume_new_entries",
            "the chart is back in sync with its feed"
        ),
        (SyncChange::Entered, None) => {}
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
