//! Where a late tape spends its time.
//!
//! The chart has always been able to say *how* late a print was: subtract its
//! timestamp from the local clock and there is one number. That number cannot
//! be acted on. A tape eighteen seconds behind looks identical whether
//! MetaTrader handed the print over late or quantick read the socket late —
//! two faults with two different fixes, and the trader is told the same thing
//! in both cases.
//!
//! So the chain is cut where the bridge can stamp it. A tick carries `time_ms`
//! (when the venue's clock says it happened) and `sent_ms` (when the bridge
//! handed the line over), both on the server clock. With the reader's own
//! arrival instant that is the whole chain, in two exact halves:
//!
//! ```text
//! venue stamp -----------------> bridge sends -----------------> chart reads
//! |<-------- terminal_lag ------>|<------ transport_lag -------->|
//! |<--------------------- arrival_lag -------------------------->|
//! ```
//!
//! `arrival_lag = terminal_lag + transport_lag` exactly, because both halves
//! come from the same two stamps and one clock read.
//!
//! **Two halves and not three, deliberately.** An earlier version split
//! `terminal_lag` again — what the terminal cost against what the bridge's
//! pump cost — from a `cursor_lag_ms` the heartbeat carried. It could not be
//! made honest. A bridge has no cheap way to ask "what is the newest tick you
//! hold that I have not sent", and every approximation of it collapses to
//! *time since the last print*, which on a stall equals the delay itself and
//! blames the pump for everything. A figure that names the wrong hop is worse
//! than one that names none, so the pump reports its own health where it can
//! actually measure it — `BRIDGE_PUMP_LIMIT` and `BRIDGE_SEND_STALLED`
//! in the Experts tab — and this module reports only what it can subtract.
//!
//! Nothing here reads a clock. The tracker accumulates from arithmetic alone
//! and is handed a clock only when a sample is drawn, which is at most once
//! every [`SAMPLE_EVERY_PRINTS`] prints — so a busy tape pays no per-print
//! system call for being measurable, and every figure below is reproducible
//! from a fixture.

/// Prints one sample may cover before the tracker asks to be read.
///
/// Small enough that a burst is measured while it is still happening, large
/// enough that the clock read behind a sample is not a per-print cost. A thin
/// tape never reaches it and is sampled on the heartbeat instead, so a symbol
/// that prints once a minute still reports.
pub const SAMPLE_EVERY_PRINTS: u32 = 64;

/// Below this, a sample names no hop at all.
///
/// Every delay has a larger half, and reporting it on a tape that is four
/// milliseconds behind would put a culprit's name on noise — on the chart, and
/// worse, in `quantick_get_diagnostics`, where something that is not looking at
/// the screen would read it as a finding. The floor is deliberately far under
/// the thresholds either consumer acts on (`stream::LAG_REPORT_MS`, the app's
/// `metrics::HIGH_LAG_MS`), so it withholds nothing anyone would use.
pub const HOP_FLOOR_MS: i64 = 100;

/// Which hop owns most of the delay in a [`LatencySample`].
///
/// Deliberately one answer rather than a table: the reading a trader acts on is
/// "who is late", and a reader that has to compare four numbers to find out is
/// a reader that does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyHop {
    /// The print was already late when the bridge handed it over: the terminal
    /// received it late, or the bridge's pump had not reached it yet. Nothing
    /// on this side of the socket can shorten either, and the Experts tab is
    /// where the two are told apart.
    Terminal,
    /// The bridge handed it over on time and quantick read it late — the
    /// socket, the decoder, or the consumer's own queue.
    Transport,
}

impl LatencyHop {
    /// Every hop this crate can name, for a caller that has to resolve one by
    /// name rather than produce one.
    ///
    /// A registry, not a convenience: the app's `QUANTICK_FAKE_LATENCY_SPLIT`
    /// hook resolves the word a validation script typed through this list, so a
    /// hop that exists is reachable by name and one that does not is refused
    /// rather than photographed. The same bargain `FootprintStyle::ALL` makes
    /// with the style hook.
    pub const ALL: [Self; 2] = [Self::Terminal, Self::Transport];

    /// Longest a [`label`](Self::label) may be, in characters.
    ///
    /// The width of the word `arrival`, and that is exactly where the number
    /// comes from. A consumer's readout has to put this word somewhere, and the
    /// one that does — quantick's status bar — puts it *in place of* `arrival`,
    /// on a row whose three sections share one width with no budget between
    /// them. Measured at 1000 px: a ten-character name overlapped the
    /// neighbouring cell outright, and even a single extra character grazed it.
    /// So the rule is not "short enough", it is **never wider than the word it
    /// replaces** — then no window can be made worse by the chart knowing more.
    /// Owned here and asserted on both sides of that boundary, so neither end
    /// can widen it alone.
    pub const MAX_LABEL_CHARS: usize = 7;

    /// The hop whose [`label`](Self::label) is `name`, if any.
    #[must_use]
    pub fn from_label(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|hop| hop.label() == name)
    }

    /// Short, fixed name for a readout. Stable enough to assert on.
    ///
    /// Held to [`MAX_LABEL_CHARS`](Self::MAX_LABEL_CHARS), which is why these
    /// are the short forms. `MT5` rather than `MetaTrader`: the feed is named
    /// MetaTrader everywhere the trader chose it, so the short form is
    /// unambiguous where it appears. `chart` rather than `quantick`: it is the
    /// word a trader uses for this side of the socket, and the hover says the
    /// precise thing — the queue and the drawing — for anyone who asks.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Terminal => "MT5",
            Self::Transport => "chart",
        }
    }
}

/// One reading of the chain, drawn from the prints seen since the last one.
///
/// Every field is milliseconds. `terminal_lag_ms` and `transport_lag_ms` are
/// `None` together: they both need the bridge's `sent_ms`, and a bridge that
/// predates it leaves the split unavailable rather than reporting a zero it did
/// not measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencySample {
    /// Newest print: venue stamp to the reader taking it off the socket. The
    /// total the two halves below add up to.
    pub arrival_lag_ms: i64,
    /// Newest print: venue stamp to the bridge handing it over.
    pub terminal_lag_ms: Option<i64>,
    /// Worst `terminal_lag_ms` over the window.
    ///
    /// A true peak, and the only one here: it is two bridge stamps subtracted
    /// per print, so every print in the window contributes its own reading with
    /// no clock involved. The arrival and transport figures cannot have one —
    /// they need the reader's clock, which is read once per sample, and
    /// applying that one instant to a print that arrived earlier measures the
    /// print's *age*, not its delay. An earlier version did exactly that and
    /// reported the heartbeat interval as latency on every healthy slow tape.
    pub terminal_lag_peak_ms: Option<i64>,
    /// Newest print: bridge handing it over to the reader taking it off the
    /// socket.
    pub transport_lag_ms: Option<i64>,
    /// How many live prints this sample covers.
    pub prints: u32,
}

impl LatencySample {
    /// The hop that owns most of this sample's delay.
    ///
    /// `None` when there is nothing to report: an older bridge that sends no
    /// `sent_ms`, or a delay under [`HOP_FLOOR_MS`], where naming a culprit
    /// would be putting a name on noise.
    #[must_use]
    pub fn dominant(&self) -> Option<LatencyHop> {
        let terminal = self.terminal_lag_ms?;
        let transport = self.transport_lag_ms?;
        if self.arrival_lag_ms < HOP_FLOOR_MS {
            return None;
        }
        // Ties go to the terminal side. A tie means the two halves are equally
        // to blame, and naming the one this process controls would send the
        // trader to look at quantick for a delay MetaTrader shares.
        if transport > terminal {
            Some(LatencyHop::Transport)
        } else {
            Some(LatencyHop::Terminal)
        }
    }
}

/// Accumulates the chain from live prints.
///
/// Per print this does one subtraction and one comparison: no clock, no
/// allocation, nothing that grows with the tape. The clock is read once, by the
/// caller, when [`Self::sample`] is called.
#[derive(Debug, Clone, Default)]
pub struct LatencyTracker {
    /// Newest live print seen since the last sample.
    newest: Option<PrintStamps>,
    /// Worst `sent_ms - time_ms` over the window.
    terminal_peak_ms: Option<i64>,
    prints: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PrintStamps {
    /// Venue stamp, server time.
    time_ms: i64,
    /// When the bridge handed the line over, server time. `None` on a bridge
    /// that predates the field.
    sent_ms: Option<i64>,
}

/// `sent_ms - time_ms`, floored at zero.
///
/// Both stamps arrive from a bridge any local process on this machine can
/// impersonate, so the arithmetic saturates rather than overflowing. The floor
/// is not paranoia either: a bridge stamps a batch once and the terminal can
/// hand it a tick *during* that batch, so a stamp fractionally older than the
/// tick it carries is an ordinary event, not a hostile one. A negative here
/// would be handed on as an inflated transport figure and blame quantick for a
/// delay that never happened.
fn terminal_lag(stamps: PrintStamps) -> Option<i64> {
    let sent = stamps.sent_ms?;
    Some(sent.saturating_sub(stamps.time_ms).max(0))
}

impl LatencyTracker {
    /// A tracker with nothing observed yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one **live** print.
    ///
    /// Backfill and paged history are deliberately not observed: their stamps
    /// are true and their age is the age of the history, so measuring latency
    /// from them would report minutes of delay on a chart that is current.
    pub fn observe_live(&mut self, time_ms: i64, sent_ms: Option<i64>) {
        let stamps = PrintStamps { time_ms, sent_ms };
        self.newest = Some(stamps);
        if let Some(terminal) = terminal_lag(stamps) {
            self.terminal_peak_ms = Some(match self.terminal_peak_ms {
                Some(peak) if peak >= terminal => peak,
                _ => terminal,
            });
        }
        self.prints = self.prints.saturating_add(1);
    }

    /// Whether enough prints have arrived to be worth a clock read.
    #[must_use]
    pub fn due(&self) -> bool {
        self.prints >= SAMPLE_EVERY_PRINTS
    }

    /// Draw a sample and start a new window.
    ///
    /// `now_utc_ms` is the caller's clock — read once, here, and nowhere in the
    /// per-print path. It must be read where the newest print came off the
    /// wire, not after handing that print downstream: a consumer that is slow
    /// to take it would otherwise have its own queueing charged to the wire.
    /// `offset_ms` is `server_time - utc` in milliseconds, the same conversion
    /// the tick mapper applies.
    ///
    /// `None` when no live print has arrived since the last sample: there is
    /// nothing to measure, and reporting the previous window again would let a
    /// wedged socket show a healthy split forever.
    pub fn sample(&mut self, now_utc_ms: i64, offset_ms: i64) -> Option<LatencySample> {
        let newest = self.newest?;
        let arrival_lag_ms = now_utc_ms
            .saturating_sub(newest.time_ms.saturating_sub(offset_ms))
            .max(0);
        let terminal_lag_ms = terminal_lag(newest);
        // Derived, not measured a second time: transport is whatever the
        // arrival figure has left after the terminal's share, so the two always
        // add up to the total above. Floored for the same reason `terminal_lag`
        // is — a terminal share larger than the total is two clocks
        // disagreeing, never a print that arrived before it was sent.
        let transport_lag_ms =
            terminal_lag_ms.map(|terminal| arrival_lag_ms.saturating_sub(terminal).max(0));
        let sample = LatencySample {
            arrival_lag_ms,
            terminal_lag_ms,
            terminal_lag_peak_ms: self.terminal_peak_ms,
            transport_lag_ms,
            prints: self.prints,
        };
        self.newest = None;
        self.terminal_peak_ms = None;
        self.prints = 0;
        Some(sample)
    }
}

#[cfg(test)]
#[path = "latency_tests.rs"]
mod latency_tests;
