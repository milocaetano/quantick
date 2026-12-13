//! One answer per symbol to "is this chart being fed, and what is it waiting
//! on?", read by every surface that says so: the header's chip and slot, the
//! overlay over an empty pane and the status word. The clock is told, never
//! read, so every threshold below is a table in the tests. A short blip shows
//! nothing, and offline **latches** until data arrives, a hand presses
//! Reconnect, or the transport stays up for [`CONNECTED_HOLD_MS`].

use quantick_orderflow::engine::CaptureStatus;

use crate::loading::LoadingTask;

#[path = "connection_state_observe.rs"]
mod observe;
#[path = "connection_state_surface.rs"]
mod surface;

/// How long a transport may be away before any surface mentions it.
pub const BLIP_MS: i64 = 2_000;
/// How long a pane must stand with no bars before the overlay covers it.
pub const OVERLAY_DELAY_MS: i64 = 2_000;
/// How long a job runs before the slot names it.
pub const SLOT_DELAY_MS: i64 = 1_000;
/// How long the slot keeps what it named, so a word can be read at all.
pub const SLOT_HOLD_MS: i64 = 500;
/// How long the attempt a press started is shown, however fast it fails.
pub const PRESS_HOLD_MS: i64 = 1_000;
/// How long a transport must stay up, unbroken, to clear the offline latch on
/// its own: a flapping feed never gets there.
pub const CONNECTED_HOLD_MS: i64 = 10_000;
/// How long after a print the data still counts as flowing, whatever a report
/// that arrives meanwhile says.
pub const DATA_FLOWING_MS: i64 = 2_000;
/// How long each step of the attempt's `.` `..` `...` lasts.
pub const ATTEMPT_DOT_MS: i64 = 500;
/// How long a print keeps answering the report standing over it: longer than
/// any thin tape's gap, short of calling a dead feed live for hours.
pub const REPORT_ANSWER_MS: i64 = 60_000;
/// How often a tab nobody is looking at is observed. The one on screen is
/// observed every frame.
pub const BACKGROUND_OBSERVE_MS: i64 = 1_000;

/// The overlay's verb over a quiet feed, and the seam's.
const NO_TRADES_VERB: &str = "No trades on";
/// The overlay's verb over a feed that is down, and the seam's.
const NO_CONNECTION_VERB: &str = "No connection to";

/// The transport as the feed reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Connecting,
    Reconnecting,
    Connected,
}

/// What the stall judgement and the provider have concluded about the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'a> {
    /// Nothing beyond what the transport says.
    None,
    /// Broken: the budget ran out, or the provider named a reason.
    Failed { provider_says: Option<&'a str> },
    /// A connected transport with nothing coming down it.
    Quiet,
}

/// What the chart can honestly say about its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Connected and not silent.
    Live,
    /// The transport is trying.
    Attempting,
    /// The stall fired. Latched: see [`next_link`].
    Offline,
    /// Connected, and silent long enough to say so.
    Quiet,
    /// A source with no transport to be up or down.
    NoTransport,
}

/// The facts one step of [`next_link`] decides from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkFacts {
    pub has_transport: bool,
    pub transport: Transport,
    pub failed: bool,
    pub quiet: bool,
    /// A print arrived within [`DATA_FLOWING_MS`].
    pub data_flowing: bool,
    /// A print arrived after the report now standing, which stays answered.
    pub report_superseded: bool,
    /// A press's minimum attempt is still running.
    pub press_holding: bool,
    /// The transport has been up, unbroken, for [`CONNECTED_HOLD_MS`].
    pub connected_held: bool,
}

/// The next link, from the last one and this frame's facts.
///
/// Data outranks every report, and a report a print answered stays answered
/// until another replaces it. Three things leave [`Link::Offline`]: a press
/// (a respawned session, which holds), data, and a transport up for
/// [`CONNECTED_HOLD_MS`]. Automatic retries never move it, so the words do not bounce.
#[must_use]
pub fn next_link(previous: Link, facts: LinkFacts) -> Link {
    if !facts.has_transport {
        return Link::NoTransport;
    }
    if facts.press_holding {
        return Link::Attempting;
    }
    if facts.data_flowing || facts.report_superseded {
        return Link::Live;
    }
    if facts.failed || (previous == Link::Offline && !facts.connected_held) {
        return Link::Offline;
    }
    if facts.quiet {
        return Link::Quiet;
    }
    if facts.transport == Transport::Connected {
        Link::Live
    } else {
        Link::Attempting
    }
}

/// `.`, `..`, `...` and round again, one step per [`ATTEMPT_DOT_MS`].
#[must_use]
fn attempt_dots(elapsed_ms: i64) -> &'static str {
    match (elapsed_ms.max(0) / ATTEMPT_DOT_MS) % 3 {
        0 => ".",
        1 => "..",
        _ => "...",
    }
}

/// One stream's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Nothing is arriving and nothing is trying.
    Idle,
    Connecting,
    Ok,
}

/// The book's dot, which has two more honest words than the other streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Book {
    Idle,
    Connecting,
    Synced,
    /// The source has none or it is switched off. Never raises the chip.
    Off,
    /// It was there and is gone, or it errored.
    Lost,
}

impl Book {
    /// The book's dot for a capture status.
    #[must_use]
    pub fn of(status: &CaptureStatus) -> Self {
        match status {
            CaptureStatus::Connecting
            | CaptureStatus::Buffering
            | CaptureStatus::SnapshotFetching
            | CaptureStatus::Resyncing { .. } => Self::Connecting,
            CaptureStatus::Live { .. } => Self::Synced,
            CaptureStatus::Disabled => Self::Off,
            CaptureStatus::Disconnected { .. } | CaptureStatus::Error => Self::Lost,
        }
    }

    /// The book's dot where it is drawn; [`Self::Off`] where it is not.
    #[must_use]
    pub fn when_drawn(drawn: bool, status: &CaptureStatus) -> Self {
        if drawn { Self::of(status) } else { Self::Off }
    }

    const fn is_settled_ok(self) -> bool {
        matches!(self, Self::Synced | Self::Off)
    }

    /// The wire and hover word.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting => "connecting",
            Self::Synced => "synced",
            Self::Off => "off",
            Self::Lost => "lost",
        }
    }
}

impl Stream {
    /// The wire and hover word.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting => "connecting",
            Self::Ok => "live",
        }
    }
}

/// The job the slot names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Job {
    pub task: LoadingTask,
    /// Measured progress in `0.0..=1.0`. `None` where the worker knows none:
    /// a percentage is never invented.
    pub fraction: Option<f32>,
}

impl Job {
    /// What the slot writes.
    #[must_use]
    pub fn text(self) -> String {
        match self.fraction {
            Some(fraction) => format!(
                "{} {:.0}%",
                self.task.label(),
                fraction.clamp(0.0, 1.0) * 100.0
            ),
            None => self.task.label().to_owned(),
        }
    }
}

/// Everything the surfaces read, and what the control plane reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConnectionState {
    pub link: Link,
    pub feed: Stream,
    pub book: Book,
    pub trades: Stream,
    /// When the transport was last seen connected, wall clock.
    pub last_connected_at: Option<i64>,
    /// When the last print arrived, wall clock.
    pub last_data_at: Option<i64>,
    pub current_job: Option<Job>,
}

/// One frame's facts for one symbol, gathered by the window.
#[derive(Debug, Clone, Copy)]
pub struct ConnectionFacts<'a> {
    pub now_ms: i64,
    pub symbol: &'a str,
    /// When this feed session was attached: moves on a respawn, and only then.
    pub attached_ms: i64,
    /// Moves whenever the tab throws its timeline away: a reload, a feed switch,
    /// a replay opening or seeking. A respawn that keeps the timeline leaves it.
    pub timeline_generation: u64,
    pub has_transport: bool,
    pub transport: Transport,
    pub verdict: Verdict<'a>,
    /// Live prints seen on this tab, a count that only rises.
    pub live_trades: u64,
    /// Some pane is on screen with no bars.
    pub empty_pane: bool,
    /// The chart holds anything at all.
    pub any_bars: bool,
    /// The flow series holds bars: the tape has seen market data, so a pane
    /// that is empty is only waiting on its own candles.
    pub flow_bars: bool,
    pub book: Book,
    pub fraction: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dot {
    pub name: &'static str,
    pub look: DotLook,
    pub hover: &'static str,
}

/// How a dot is inked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotLook {
    Faint,
    Pulsing,
    Solid,
}

/// What the overlay writes: `{verb} {symbol}`, then the meta line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayWords {
    pub verb: &'static str,
    pub meta: String,
    /// The one input the overlay has.
    pub reconnect: bool,
}

/// What the status bar's first cell says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusWord {
    pub word: &'static str,
    /// Only an attempt moves.
    pub pulses: bool,
    /// `m:ss` since the last print, beside `offline` with bars on the chart.
    pub age: Option<String>,
    /// The one-click Reconnect beside it: only while no overlay offers one.
    pub reconnect: bool,
}

/// The frame-to-frame memory behind [`ConnectionState`], one per tab (one symbol).
#[derive(Debug, Clone)]
pub struct ConnectionTracker {
    symbol: String,
    timeline_generation: u64,
    state: ConnectionState,
    attached_ms: Option<i64>,
    /// When the current attach started, against which startup settles.
    settle_from_ms: i64,
    /// Set by a respawn on the same timeline: an attempt a hand asked for.
    pressed: bool,
    press_hold_until: i64,
    attempting_since: i64,
    /// What the current attempt interrupted, which a blip goes on saying.
    before_attempt: Link,
    connected_since: Option<i64>,
    observed_ms: Option<i64>,
    /// Whether the overlay has room for its control; the status bar offers
    /// Reconnect when it has not.
    control_fits: bool,
    live_trades: u64,
    book_shown: Book,
    book_raw: Book,
    book_raw_since: i64,
    provider_says: Option<String>,
    /// The failure report seen last frame, by its words: the provider's, or
    /// `None` inside for one the stall inferred.
    standing_report: Option<Option<String>>,
    /// A print has arrived since [`Self::standing_report`] first stood.
    report_superseded: bool,
    empty_since: Option<i64>,
    any_bars: bool,
    settling: bool,
    /// The feed's own loop is still trying.
    retrying: bool,
    job_started: [Option<i64>; LoadingTask::ALL.len()],
    job_shown_since: i64,
    any_job: bool,
}

impl Default for ConnectionTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectionTracker {
    #[must_use]
    pub fn new() -> Self {
        Self {
            symbol: String::new(),
            timeline_generation: 0,
            state: ConnectionState {
                link: Link::Attempting,
                feed: Stream::Idle,
                book: Book::Off,
                trades: Stream::Idle,
                last_connected_at: None,
                last_data_at: None,
                current_job: None,
            },
            attached_ms: None,
            settle_from_ms: 0,
            pressed: false,
            press_hold_until: i64::MIN,
            attempting_since: 0,
            before_attempt: Link::Attempting,
            connected_since: None,
            observed_ms: None,
            control_fits: true,
            live_trades: 0,
            book_shown: Book::Off,
            book_raw: Book::Off,
            book_raw_since: 0,
            provider_says: None,
            standing_report: None,
            report_superseded: false,
            empty_since: None,
            any_bars: false,
            settling: true,
            retrying: false,
            job_started: [None; LoadingTask::ALL.len()],
            job_shown_since: 0,
            any_job: false,
        }
    }

    /// The state as of the last [`Self::observe`].
    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.state
    }

    /// Whether a tab nobody is looking at is due another [`Self::observe`].
    #[must_use]
    pub fn background_due(&self, now_ms: i64) -> bool {
        self.observed_ms
            .is_none_or(|at| now_ms.saturating_sub(at) >= BACKGROUND_OBSERVE_MS)
    }

    /// Say whether the overlay's control fits its rect this frame. Told before
    /// either surface draws, so exactly one of them offers Reconnect.
    pub fn set_overlay_control_fits(&mut self, fits: bool) {
        self.control_fits = fits;
    }
}

fn stream_dot(name: &'static str, stream: Stream, hovers: [&'static str; 3]) -> Dot {
    let [connecting, live, idle] = hovers;
    let (look, hover) = match stream {
        Stream::Connecting => (DotLook::Pulsing, connecting),
        Stream::Ok => (DotLook::Solid, live),
        Stream::Idle => (DotLook::Faint, idle),
    };
    Dot { name, look, hover }
}

fn book_dot(book: Book) -> Dot {
    let (look, hover) = match book {
        Book::Connecting => (DotLook::Pulsing, "book connecting"),
        Book::Synced => (DotLook::Solid, "book synced"),
        Book::Idle => (DotLook::Faint, "book idle"),
        Book::Off => (DotLook::Faint, "book off"),
        Book::Lost => (DotLook::Faint, "book lost"),
    };
    Dot {
        name: "book",
        look,
        hover,
    }
}

/// A duration as the meta line says it: `42 s`, `3 min`, `2 h`.
#[must_use]
pub fn spoken_ago(ms: i64) -> String {
    let seconds = ms.max(0) / 1_000;
    if seconds < 90 {
        format!("{seconds} s")
    } else if seconds < 90 * 60 {
        format!("{} min", seconds / 60)
    } else {
        format!("{} h", seconds / 3_600)
    }
}

/// A duration on the status bar's clock: `0:42`, `1:02:09`.
#[must_use]
pub fn clock_age(ms: i64) -> String {
    let seconds = ms.max(0) / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
#[path = "connection_state_tests.rs"]
mod connection_state_tests;
