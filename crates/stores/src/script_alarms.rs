//! The alarms indicator scripts raised this session, newest kept, for the
//! sound/toast delivery and the `alerts.script.history` read.
//!
//! Session-scoped and never persisted.
use quantick_alerts::SourceContext;
use quantick_engine::bar_registry::BarConfiguration;
/// Re-exported for readers kept off the indicator crate (control-handlers).
pub use quantick_indicators::{FiredAlert, ScriptAlarm};
use std::collections::VecDeque;

/// How many alarms the log keeps; the oldest goes first.
pub const SCRIPT_ALARM_CAPACITY: usize = 256;

/// An alarm labelled with the market and chart whose bar raised it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised {
    /// The live feed, or the recording a replay plays.
    pub source: SourceContext,
    pub symbol: String,
    /// The chart's bars in a few words: `Renko 6`, `1m`.
    pub chart: String,
    pub alarm: ScriptAlarm,
}

/// Where a tab's bars close, borrowed so tagging a print does not allocate.
#[derive(Debug, Clone, Copy)]
pub enum SourceRef<'a> {
    Live(&'a str),
    Replay(&'a std::path::Path),
}

impl SourceRef<'_> {
    #[must_use]
    pub fn to_context(self) -> SourceContext {
        match self {
            Self::Live(feed) => SourceContext::Live {
                feed: feed.to_owned(),
            },
            Self::Replay(path) => SourceContext::Replay {
                recording: path.to_string_lossy().into_owned(),
            },
        }
    }

    fn is(self, source: &SourceContext) -> bool {
        match (self, source) {
            (Self::Live(feed), SourceContext::Live { feed: kept }) => feed == kept,
            (Self::Replay(path), SourceContext::Replay { recording }) => {
                path.to_string_lossy() == recording.as_str()
            }
            _ => false,
        }
    }
}

/// Labels a tab remembers, least recently used out first: alarms arrive a
/// frame or so after their bar closed, so only the last few are in flight.
pub const LABELS_KEPT: usize = 16;

#[derive(Debug)]
struct Label {
    tag: u64,
    source: SourceContext,
    symbol: String,
    chart: BarConfiguration,
}

/// A tab's market and chart labels by tag. Each closed bar carries its tag to
/// the indicators and each alarm echoes it, so a switch between the close and
/// the alarm's arrival cannot relabel it.
#[derive(Debug, Default)]
pub struct AlarmLabels {
    labels: VecDeque<Label>,
    last_tag: u64,
}

impl AlarmLabels {
    /// The tag for bars `chart` closes on `source`/`symbol`; new only for a
    /// label not already kept.
    pub fn tag(&mut self, source: SourceRef<'_>, symbol: &str, chart: BarConfiguration) -> u64 {
        let kept = self.labels.iter().rposition(|label| {
            label.chart == chart && label.symbol == symbol && source.is(&label.source)
        });
        if let Some(at) = kept {
            // Panes tag print by print in turn; keep every live one recent.
            if at + 1 != self.labels.len()
                && let Some(label) = self.labels.remove(at)
            {
                self.labels.push_back(label);
            }
            if let Some(label) = self.labels.back() {
                return label.tag;
            }
        }
        self.last_tag += 1;
        if self.labels.len() == LABELS_KEPT {
            self.labels.pop_front();
        }
        self.labels.push_back(Label {
            tag: self.last_tag,
            source: source.to_context(),
            symbol: symbol.to_owned(),
            chart,
        });
        self.last_tag
    }

    /// Tags for the charts of a print landing on `source` and `symbol`.
    pub fn on<'a>(&'a mut self, source: SourceRef<'a>, symbol: &'a str) -> Tagger<'a> {
        Tagger {
            labels: self,
            source,
            symbol,
        }
    }

    /// `alarm` labelled by its tag; `None` for a tag unknown or forgotten.
    #[must_use]
    pub fn raise(&self, alarm: ScriptAlarm) -> Option<Raised> {
        let label = self.labels.iter().find(|label| label.tag == alarm.tag)?;
        Some(Raised {
            source: label.source.clone(),
            symbol: label.symbol.clone(),
            chart: label.chart.caption(),
            alarm,
        })
    }
}

/// A tab's labels bound to one print's market.
pub struct Tagger<'a> {
    labels: &'a mut AlarmLabels,
    source: SourceRef<'a>,
    symbol: &'a str,
}

impl Tagger<'_> {
    pub fn tag(&mut self, chart: BarConfiguration) -> u64 {
        self.labels.tag(self.source, self.symbol, chart)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptAlarmEntry {
    /// Increasing from 1 for the session; never reused.
    pub sequence: u64,
    /// When the window delivered it, UTC milliseconds.
    pub utc_ms: i64,
    pub raised: Raised,
}

impl ScriptAlarmEntry {
    /// The toast text; a replay's alarm says so.
    #[must_use]
    pub fn notice(&self) -> String {
        let Raised {
            source,
            symbol,
            chart,
            alarm,
        } = &self.raised;
        let alert = &alarm.alert;
        let mut notice = format!("{symbol} {chart} · {}: {}", alarm.indicator, alert.title);
        if alert.message != alert.title {
            notice.push_str(" — ");
            notice.push_str(&alert.message);
        }
        if matches!(source, SourceContext::Replay { .. }) {
            notice.push_str(" (replay)");
        }
        notice
    }
}

/// The shortest gap between two script-alarm sounds, across every tab.
pub const RING_GAP_MS: u64 = 3_000;

/// When script alarms may sound. The first after a quiet gap rings at once;
/// alarms within [`RING_GAP_MS`] wait, then one ring names the newest with
/// `(+N)`. Sound and toast only: every alarm is still recorded. Told the time.
#[derive(Debug, Default)]
struct RingGate {
    /// Caller's monotonic clock, ms.
    last_ring_ms: Option<u64>,
    /// The newest alarm waiting to ring, and how many wait with it.
    held: Option<(ScriptAlarmEntry, usize)>,
}

impl RingGate {
    fn hold(&mut self, entry: &ScriptAlarmEntry) {
        let waiting = self.held.take().map_or(0, |(_, count)| count);
        self.held = Some((entry.clone(), waiting + 1));
    }

    fn ring(&mut self, now_ms: u64) -> Option<String> {
        let quiet = self
            .last_ring_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= RING_GAP_MS);
        if !quiet {
            return None;
        }
        let (newest, count) = self.held.take()?;
        self.last_ring_ms = Some(now_ms);
        let mut notice = newest.notice();
        if count > 1 {
            notice.push_str(&format!(" (+{})", count - 1));
        }
        Some(notice)
    }
}

#[derive(Debug, Default)]
pub struct ScriptAlarmLog {
    entries: VecDeque<ScriptAlarmEntry>,
    last_sequence: u64,
    gate: RingGate,
}

impl ScriptAlarmLog {
    /// Record `alarms`, in order, delivered at `utc_ms`; answers the new
    /// entries.
    pub fn record(
        &mut self,
        alarms: impl IntoIterator<Item = Raised>,
        utc_ms: i64,
    ) -> Vec<ScriptAlarmEntry> {
        let mut recorded = Vec::new();
        for raised in alarms {
            self.last_sequence += 1;
            let entry = ScriptAlarmEntry {
                sequence: self.last_sequence,
                utc_ms,
                raised,
            };
            if self.entries.len() == SCRIPT_ALARM_CAPACITY {
                self.entries.pop_front();
            }
            self.entries.push_back(entry.clone());
            self.gate.hold(&entry);
            recorded.push(entry);
        }
        recorded
    }

    /// The toast to show with one sound now, if the alarms since the last
    /// ring may sound at `now_ms` (monotonic ms). Ask every frame: a burst's
    /// last alarms ring once the gap passes, unprompted.
    pub fn ring(&mut self, now_ms: u64) -> Option<String> {
        self.gate.ring(now_ms)
    }

    /// The kept entries with a sequence above `after` (all with `None`),
    /// oldest first.
    pub fn after(&self, after: Option<u64>) -> impl Iterator<Item = &ScriptAlarmEntry> {
        let after = after.unwrap_or(0);
        self.entries
            .iter()
            .filter(move |entry| entry.sequence > after)
    }

    /// The sequence of the newest alarm ever recorded (0: none yet).
    #[must_use]
    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    /// The sequence of the oldest alarm still kept (0: none kept). A reader
    /// whose `after` is below this minus one has missed the alarms between.
    #[must_use]
    pub fn oldest_sequence(&self) -> u64 {
        self.entries.front().map_or(0, |entry| entry.sequence)
    }
}

#[cfg(test)]
#[path = "script_alarms_tests.rs"]
mod script_alarms_tests;
