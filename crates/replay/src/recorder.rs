//! Deal recording: the venue's session deal counter, kept and written down.
//!
//! MetaTrader keeps no deal count per tick, only a running session total that
//! exists while the session is on, so a `trades` chart (bars every N deals) can
//! be rebuilt for a day only from readings written down live. This module holds
//! those readings, appends them to one file per symbol and day, and reads them
//! back. Recording belongs to the **asset**, never to the pane.
//!
//! [`RecState::Recording`] means written down now; [`RecState::Recorded`] means
//! what is on screen came from a file. Prints the rule cannot place (before the
//! first reading, or an unrecorded day) are reported as a number, never a bar.
//!
//! # The file
//!
//! `<dir>/<SYMBOL>/<YYYY-MM-DD>.deals`, text, append-only:
//!
//! ```text
//! # quantick-deals v1 symbol=WINV26 day=2026-09-03 tz_minutes=-180
//! 1788436967023 1990
//! +20 +13
//! ```
//!
//! The first data line is absolute, every later one a delta from the line
//! before (a 20 ms poll all day is a million lines). The day is the one the
//! first reading fell on in the display timezone; a reading on the next day
//! rotates to the next file. The directory is `QUANTICK_DEALS_DIR`, then the
//! `[deals] dir` config key, then `deals/` in the cockpit home
//! (`Documents/Quantick`).

use std::fs;

use std::io;

use std::path::{Path, PathBuf};

use std::rc::Rc;

use quantick_engine::DealSample;
use quantick_engine::civil::{CivilDate, TzOffset, civil_utc};

mod command;
pub use command::DealEffect;

/// How long the counter may stand still while prints keep coming before REC
/// calls it stale: three terminal readings (~31 s apart on B3). Distinct from
/// the engine's `READING_MAX_AGE_MS`: the interface warns long before the
/// builder gives up.
pub const STALE_AFTER_MS: i64 = 90_000;

/// How often the file buffer reaches the disk while recording.
pub const FLUSH_EVERY_MS: i64 = 1_000;

/// A day whose first reading is below this counted from the open: the
/// counter had barely started when the recording did.
pub const FROM_OPEN_MAX_DEALS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingHook {
    /// Start recording as soon as the feed can count, whatever the default.
    On,
    /// Never start on its own, whatever the default.
    Off,
    /// Open the REC popover on the first frame it can be drawn.
    Menu,
}

impl RecordingHook {
    #[must_use]
    pub fn parse(value: Option<&str>) -> Option<Self> {
        match value? {
            "on" | "1" => Some(Self::On),
            "off" | "0" => Some(Self::Off),
            "menu" => Some(Self::Menu),
            _ => None,
        }
    }

    #[must_use]
    pub fn default_override(self) -> Option<bool> {
        match self {
            Self::On => Some(true),
            Self::Off => Some(false),
            Self::Menu => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DealRecordingAction {
    Start,
    /// Stop writing. What was written stays; the day reopens as partial.
    Stop,
    ShowAsTrades,
    OpenFolder,
    /// Load the readings of a recorded day into the tab's panes, by index
    /// into [`RecordingView::days`].
    LoadDay(usize),
    /// [`Self::LoadDay`] and [`Self::Start`] as one act, both or neither:
    /// the control plane's, when one call asks for both.
    LoadDayAndStart(usize),
}

/// A recorder operation refused before it could deliver its requested state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DealRecordingError {
    NotConfigured,
    CounterUnavailable,
    UnknownDay(usize),
    ActiveDay(String),
    Storage(String),
}

impl std::fmt::Display for DealRecordingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => {
                f.write_str("the recorder is not configured for this market yet")
            }
            Self::CounterUnavailable => {
                f.write_str("this source declares no deal counter; nothing to record")
            }
            Self::UnknownDay(index) => write!(f, "no recorded day exists at index {index}"),
            Self::ActiveDay(day) => write!(
                f,
                "{day} is the day being recorded; its readings are already on the chart"
            ),
            Self::Storage(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for DealRecordingError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecState {
    /// The feed has no deal counter: no REC at all here.
    Unsupported,
    /// Counting is possible and nothing is being written.
    Off,
    /// Readings arrive and are being written down.
    Recording,
    /// Recording, but the counter has not moved while the tape has.
    Stale,
    /// Not recording; readings on screen came from a file.
    Recorded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedDay {
    /// `YYYY-MM-DD`, from the file name.
    pub day: String,
    pub first: DealSample,
    pub last: DealSample,
    pub samples: u64,
    pub path: PathBuf,
}

impl RecordedDay {
    /// Whether the recording started with the counter barely begun: the open.
    #[must_use]
    pub fn started_at_open(&self) -> bool {
        self.first.session_deals < FROM_OPEN_MAX_DEALS
    }

    /// `09:00:00 – 18:25:03 · 5 821 205 deals`, in the display timezone.
    #[must_use]
    pub fn coverage(&self, tz_minutes: i32) -> String {
        format!(
            "{} – {} · {} deals",
            fmt_hms(self.first.time_ms, tz_minutes),
            fmt_hms(self.last.time_ms, tz_minutes),
            fmt_count(self.last.session_deals)
        )
    }

    /// `complete` when the recording ran from the open; `from HH:MM`
    /// otherwise. A recording cannot know the close, so it never claims one.
    #[must_use]
    pub fn label(&self, tz_minutes: i32) -> String {
        if self.started_at_open() {
            "from open".to_owned()
        } else {
            format!("from {}", fmt_hms(self.first.time_ms, tz_minutes))
        }
    }
}

type Recording = crate::deals::DealRecordingWriter;

pub fn read_file(path: &Path) -> io::Result<crate::deals::DealFile> {
    crate::deals::read_file(path)
}

pub type DayCache = crate::deals::DayCache;

/// Every recorded day under \`dir/symbol\`, oldest first.
#[must_use]
pub fn scan_days(dir: &Path, symbol: &str, cache: &mut DayCache) -> Rc<[RecordedDay]> {
    let folder = dir.join(quantick_engine::civil::sanitize_symbol(symbol));
    Rc::from(
        crate::deals::scan_days(&folder, cache)
            .into_iter()
            .map(|day| RecordedDay {
                day: day.day,
                first: day.first,
                last: day.last,
                samples: day.samples,
                path: day.path,
            })
            .collect::<Vec<_>>(),
    )
}

#[derive(Debug)]
pub struct DealRecorder {
    feed_id: String,
    symbol: String,
    dir: PathBuf,
    tz_minutes: i32,
    /// The display offset the open file's day was named in: a display timezone
    /// changed mid-session must not rotate a running recording into a second file.
    file_tz_minutes: i32,
    available: bool,
    /// Start on the first frame the feed can count, unless already decided.
    default_on: bool,
    /// The default has been applied (or declined by a hand); never twice.
    auto_started: bool,
    enabled: bool,
    first_reading: Option<DealSample>,
    latest: Option<DealSample>,
    /// Where the open file starts: its first line, resumed or written ("since").
    recording_since_ms: Option<i64>,
    recording: Option<Recording>,
    error: Option<String>,
    days: Rc<[RecordedDay]>,
    day_cache: DayCache,
    loaded_days: Vec<String>,
    configured: bool,
    stash: Vec<DealSample>,
}

impl DealRecorder {
    #[must_use]
    pub fn new(symbol: impl Into<String>, dir: PathBuf, default_on: bool) -> Self {
        Self::with_cache(symbol, dir, default_on, DayCache::new())
    }

    /// [`Self::new`] carrying the scan cache of the recorder it replaces, so
    /// a market switch does not re-parse a month of day files.
    #[must_use]
    pub fn with_cache(
        symbol: impl Into<String>,
        dir: PathBuf,
        default_on: bool,
        mut day_cache: DayCache,
    ) -> Self {
        let symbol = symbol.into();
        let configured = !dir.as_os_str().is_empty();
        let days = if dir.as_os_str().is_empty() {
            Rc::from(Vec::new())
        } else {
            scan_days(&dir, &symbol, &mut day_cache)
        };
        Self {
            feed_id: String::new(),
            symbol,
            dir,
            tz_minutes: 0,
            file_tz_minutes: 0,
            available: false,
            default_on,
            auto_started: false,
            enabled: false,
            first_reading: None,
            latest: None,
            recording_since_ms: None,
            recording: None,
            error: None,
            days,
            day_cache,
            loaded_days: Vec::new(),
            configured,
            stash: Vec::new(),
        }
    }

    /// Put the live market's readings aside: a replay's prints must not join
    /// them, and the pane reset would otherwise lose readings counted with REC off.
    pub fn stash(&mut self, readings: Vec<DealSample>) {
        // A replay opened over a replay hands in the first one's empty
        // panes; the live readings already put aside are the ones to keep.
        if !readings.is_empty() || self.stash.is_empty() {
            self.stash = readings;
        }
    }

    pub fn take_stash(&mut self) -> Vec<DealSample> {
        std::mem::take(&mut self.stash)
    }

    pub fn take_day_cache(&mut self) -> DayCache {
        std::mem::take(&mut self.day_cache)
    }

    /// The recorder a tab is constructed with, before the app knows its market:
    /// records nothing, scans nothing, and answers [`Self::is_for`] with `false`.
    #[must_use]
    pub fn placeholder(symbol: impl Into<String>) -> Self {
        let mut recorder = Self::new(symbol, PathBuf::new(), false);
        recorder.configured = false;
        recorder
    }

    /// Whether this recorder was built for `symbol`; checked every frame so
    /// every tab ends up with a recorder for the market it streams.
    #[must_use]
    pub fn is_for(&self, feed_id: &str, symbol: &str) -> bool {
        self.configured && self.feed_id == feed_id && self.symbol == symbol
    }

    /// Name the feed this recorder serves. Two feeds must not append to one
    /// file, so a feed switch under the same symbol gets a new recorder.
    #[must_use]
    pub fn for_feed(mut self, feed_id: impl Into<String>) -> Self {
        self.feed_id = feed_id.into();
        self
    }

    /// Keep this recorder on `market` (feed id, symbol) in `tz_minutes`. One
    /// already for it only takes the timezone; otherwise it stops, and the
    /// recorder `make` builds over its day cache replaces it, told the
    /// timezone and whether the feed counts deals.
    pub fn retarget(
        &mut self,
        (feed_id, symbol): (&str, &str),
        tz_minutes: i32,
        available: bool,
        make: impl FnOnce(DayCache) -> Self,
    ) {
        self.set_timezone(tz_minutes);
        if self.is_for(feed_id, symbol) {
            return;
        }
        self.stop();
        let mut next = make(self.take_day_cache());
        next.set_timezone(tz_minutes);
        next.set_available(available);
        *self = next;
    }

    pub fn set_timezone(&mut self, tz_minutes: i32) {
        self.tz_minutes = tz_minutes;
    }

    pub fn set_available(&mut self, available: bool) {
        self.available = available;
    }

    /// Change the default; a recorder that already decided is left alone.
    pub fn set_default(&mut self, default_on: bool) {
        self.default_on = default_on;
    }

    #[must_use]
    pub fn auto_start_due(&self) -> bool {
        self.available && self.default_on && !self.auto_started && !self.enabled
    }

    /// Start recording. Returns the readings today's file already held, for
    /// the caller's panes: a restart resumes the day.
    pub fn start(&mut self, now_ms: i64) -> Vec<DealSample> {
        if !self.configured {
            // A placeholder has no folder: writing would land beside the
            // working directory.
            self.error = Some("the recorder is not configured for this market yet".to_owned());
            return Vec::new();
        }
        if self.enabled {
            return Vec::new();
        }
        if !self.available {
            // Reachable from the control plane; the button never offers it.
            self.error = Some("this source declares no deal counter; nothing to record".to_owned());
            return Vec::new();
        }
        self.enabled = true;
        self.error = None;
        // The tape's day while the reading in hand is current, the clock's
        // otherwise: a reading left over from last night names yesterday.
        let current = self
            .latest
            .filter(|s| now_ms.saturating_sub(s.time_ms) <= STALE_AFTER_MS);
        let day = day_of(current.map_or(now_ms, |s| s.time_ms), self.tz_minutes);
        let resumed = self.open_day(&day);
        self.recording_since_ms = resumed.first().map(|s| s.time_ms);
        if self.recording.is_some()
            && let Some(latest) = current
        {
            // The reading already in hand is the file's first line, or the
            // first window goes uncounted.
            self.append(latest, now_ms);
        }
        if self.recording.is_none() {
            // The open failed and said why: Off with the reason, and REC
            // pressed again retries.
            self.enabled = false;
        } else {
            // Decided only by a start that records: a refused one, above or
            // by its file, leaves the config's default to fire later.
            self.auto_started = true;
        }
        resumed
    }

    /// Start, reporting a refusal as a typed result for control callers.
    pub fn start_checked(&mut self, now_ms: i64) -> Result<Vec<DealSample>, DealRecordingError> {
        if let Some(refusal) = self.start_refusal() {
            return Err(refusal);
        }
        let was_enabled = self.enabled;
        let resumed = self.start(now_ms);
        if !was_enabled && !self.enabled {
            return Err(DealRecordingError::Storage(
                self.error
                    .clone()
                    .unwrap_or_else(|| "the recording could not be started".to_owned()),
            ));
        }
        Ok(resumed)
    }

    /// Stop recording and flush. The file stays; the day is partial.
    pub fn stop(&mut self) {
        self.auto_started = true;
        self.enabled = false;
        self.recording_since_ms = None;
        self.close_recording();
    }

    fn open_day(&mut self, day: &str) -> Vec<DealSample> {
        self.close_recording();
        let folder = self
            .dir
            .join(quantick_engine::civil::sanitize_symbol(&self.symbol));
        match Recording::open(&folder, &self.symbol, day, self.tz_minutes) {
            Ok((recording, existing)) => {
                // A resumed day is the recording, not a loaded one: a later
                // Stop leaves the chart counting live.
                self.recording = Some(recording);
                self.file_tz_minutes = self.tz_minutes;
                existing
            }
            Err(error) => {
                self.error = Some(format!("cannot write the recording: {error}"));
                Vec::new()
            }
        }
    }

    fn close_recording(&mut self) {
        if let Some(mut recording) = self.recording.take() {
            if let Err(error) = recording.flush() {
                self.error = Some(format!("cannot write the recording: {error}"));
            }
            // Cache the entry under the flushed file's stamp so the scan does
            // not re-parse a day of lines on the interface's thread.
            if let (Some(first), Some(last)) = (recording.first, recording.last) {
                let stamp = fs::metadata(&recording.path)
                    .map(|meta| (meta.len(), meta.modified().ok()))
                    .unwrap_or((0, None));
                let day = crate::deals::RecordedDealDay {
                    day: recording.day.clone(),
                    first,
                    last,
                    samples: recording.held + recording.written,
                    path: recording.path.clone(),
                };
                self.day_cache
                    .insert(recording.path.clone(), (stamp.0, stamp.1, day));
            }
        }
        self.days = scan_days(&self.dir, &self.symbol, &mut self.day_cache);
    }

    /// One reading from the feed, at wall-clock `now_ms`. Returns the readings
    /// a day file already held when this reading rotated into it, like
    /// [`Self::start`].
    pub fn observe(&mut self, sample: DealSample, now_ms: i64) -> Vec<DealSample> {
        self.first_reading.get_or_insert(sample);
        self.latest = Some(sample);
        if !self.enabled {
            return Vec::new();
        }
        // Judged in the open file's own offset, so a display timezone changed
        // mid-session names the *next* day's file and never rotates this one.
        let tz_minutes = if self.recording.is_some() {
            self.file_tz_minutes
        } else {
            self.tz_minutes
        };
        let day = day_of(sample.time_ms, tz_minutes);
        // Forward only: a reading stamped behind the open file (a bridge
        // restarted with another clock offset) stays in the open day.
        if self.recording.as_ref().is_none_or(|r| day > r.day) {
            // Midnight in the display timezone: open the day's file. A failed
            // open turns recording off with its reason, so readings do not
            // retry it fifty times a second.
            let resumed = self.open_day(&day);
            self.recording_since_ms = resumed.first().map(|s| s.time_ms);
            if self.recording.is_none() {
                self.enabled = false;
                return resumed;
            }
            self.append(sample, now_ms);
            return resumed;
        }
        self.append(sample, now_ms);
        Vec::new()
    }

    fn append(&mut self, sample: DealSample, now_ms: i64) {
        if let Some(recording) = self.recording.as_mut() {
            match recording.append(sample, now_ms) {
                Ok(()) => {
                    self.recording_since_ms.get_or_insert(sample.time_ms);
                }
                Err(error) => {
                    self.error = Some(format!("cannot write the recording: {error}"));
                }
            }
        }
    }

    pub fn flush_if_due(&mut self, now_ms: i64) {
        if let Some(recording) = self.recording.as_mut()
            && let Err(error) = recording.flush_if_due(now_ms, FLUSH_EVERY_MS)
        {
            self.error = Some(format!("cannot write the recording: {error}"));
        }
    }

    /// Read a recorded day's readings for the caller's panes, by index into
    /// the recorder's `days`.
    pub fn load_day(&mut self, index: usize) -> Vec<DealSample> {
        let Some(day) = self.days.get(index).cloned() else {
            return Vec::new();
        };
        if self.recording.as_ref().is_some_and(|r| r.day == day.day) {
            // The popover hides this row; the control plane does not. Marking
            // the day being recorded as loaded would read "recorded" after Stop.
            self.error = Some(format!(
                "{} is the day being recorded; its readings are already on the chart",
                day.day
            ));
            return Vec::new();
        }
        match read_file(&day.path) {
            Ok(file) => {
                if !self.loaded_days.contains(&file.day) {
                    self.loaded_days.push(file.day);
                }
                self.error = None;
                file.samples
            }
            Err(error) => {
                self.error = Some(format!("cannot read the recording: {error}"));
                Vec::new()
            }
        }
    }

    /// Load a day, reporting refusal or failure as a typed result.
    pub fn load_day_checked(
        &mut self,
        index: usize,
    ) -> Result<Vec<DealSample>, DealRecordingError> {
        let Some(day) = self.days.get(index) else {
            return Err(DealRecordingError::UnknownDay(index));
        };
        if self
            .recording
            .as_ref()
            .is_some_and(|open| open.day == day.day)
        {
            return Err(DealRecordingError::ActiveDay(day.day.clone()));
        }
        let loaded = self.load_day(index);
        if let Some(error) = &self.error {
            return Err(DealRecordingError::Storage(error.clone()));
        }
        Ok(loaded)
    }

    /// The state, judged on the tape's own clock (`latest_trade_ms` is the
    /// newest print the tab holds): stale when prints keep arriving
    /// [`STALE_AFTER_MS`] past the newest reading, so a quiet tape never reads
    /// as a stopped counter.
    #[must_use]
    pub fn state(&self, latest_trade_ms: Option<i64>) -> RecState {
        // Writing first: a feed reload resets capabilities until the next
        // hello, and an appending recorder must not read as "unsupported".
        if !self.enabled {
            // "Recorded" only while no live counter arrives: a loaded day beside
            // a moving counter is counting live. Live means a reading fresh
            // against the tape.
            let live = self.available
                && self
                    .counter_age_ms(latest_trade_ms)
                    .is_some_and(|age| age < STALE_AFTER_MS);
            return match (self.loaded_days.is_empty() || live, self.available) {
                (false, _) => RecState::Recorded,
                (true, false) => RecState::Unsupported,
                (true, true) => RecState::Off,
            };
        }
        if self.counter_stale(latest_trade_ms) {
            RecState::Stale
        } else {
            RecState::Recording
        }
    }

    /// The counter stands still while prints keep coming, REC on or off.
    fn counter_stale(&self, latest_trade_ms: Option<i64>) -> bool {
        self.counter_age_ms(latest_trade_ms)
            .is_some_and(|age| age >= STALE_AFTER_MS)
    }

    /// How far the tape has moved past the newest reading, on the tape's
    /// clock; none before the first reading or the first print.
    fn counter_age_ms(&self, latest_trade_ms: Option<i64>) -> Option<i64> {
        let newest = self.latest?.time_ms;
        latest_trade_ms.map(|trade| trade.saturating_sub(newest).max(0))
    }

    #[must_use]
    pub fn view(&self, latest_trade_ms: Option<i64>) -> RecordingView {
        RecordingView {
            symbol: self.symbol.clone(),
            state: self.state(latest_trade_ms),
            reading: self.latest.map(|s| s.session_deals),
            since_ms: self.recording_since_ms,
            first_reading_ms: self.first_reading.map(|s| s.time_ms),
            counter_age_ms: self.counter_age_ms(latest_trade_ms),
            counter_stale: self.counter_stale(latest_trade_ms),
            default_on: self.default_on,
            written: self.recording.as_ref().map_or(0, |r| r.written),
            path: self.recording.as_ref().map(|r| r.path.clone()),
            dir: self.dir.clone(),
            error: self.error.clone(),
            days: self.days.clone(),
            loaded_days: self.loaded_days.clone(),
            tz_minutes: self.tz_minutes,
        }
    }

    /// Per drain: learn what the feed can count, honour the default once, and
    /// flush on schedule. Returns what a start resumed from today's file.
    pub fn tick(&mut self, available: bool, now_ms: i64) -> Vec<DealSample> {
        self.set_available(available);
        let resumed = if self.auto_start_due() {
            let resumed = self.start(now_ms);
            // Applied once even when today's file will not open, a refusal
            // `start_refusal` does not name: the drain must not retry the open
            // every frame, and REC pressed again does. Only an up-front
            // refusal leaves the default to fire later.
            self.auto_started |= self.start_refusal().is_none();
            resumed
        } else {
            Vec::new()
        };
        self.flush_if_due(now_ms);
        resumed
    }

    /// The recorder as the chrome sees it beside the live market, or none
    /// where no REC control is drawn at all: while a replay holds the tab,
    /// and on a feed with no counter and nothing loaded.
    #[must_use]
    pub fn live_view(
        &self,
        replaying: bool,
        latest_trade_ms: Option<i64>,
    ) -> Option<RecordingView> {
        if replaying {
            return None;
        }
        let view = self.view(latest_trade_ms);
        view.supported().then_some(view)
    }

    /// What the chart-corner chip reads. Not [`Self::live_view`], which
    /// withholds the no-count chip a counterless `trades` pane owes.
    #[must_use]
    pub fn chip_view(&self, replaying: bool, latest_trade_ms: Option<i64>) -> RecordingView {
        let mut view = self.view(latest_trade_ms);
        if replaying {
            // A replay is not this recorder's tape: the only chip it can earn is
            // the no-count one, never "recording" over another day's prints.
            view.state = RecState::Unsupported;
            view.loaded_days.clear();
        }
        view
    }
}

/// What every REC surface reads: button, popover, chip, status cell, control plane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingView {
    pub symbol: String,
    pub state: RecState,
    /// The newest reading, if any arrived this session.
    pub reading: Option<u64>,
    /// Where the open file starts, on the tape's clock, resumed or written.
    pub since_ms: Option<i64>,
    /// When the first reading of this run arrived, written or not.
    pub first_reading_ms: Option<i64>,
    pub counter_age_ms: Option<i64>,
    /// Lines written to the open file this run.
    pub written: u64,
    pub path: Option<PathBuf>,
    pub dir: PathBuf,
    pub error: Option<String>,
    /// The recorded days, oldest first, shared per view.
    pub days: Rc<[RecordedDay]>,
    /// Days whose readings were loaded into the panes this session.
    pub loaded_days: Vec<String>,
    pub tz_minutes: i32,
    /// The standing choice this recorder opens on: record by default.
    pub default_on: bool,
    /// The counter has not moved for [`STALE_AFTER_MS`] of tape while prints
    /// kept coming, REC on or off. With `reading == Some(0)` it never moved.
    pub counter_stale: bool,
}

impl RecordingView {
    /// Whether the feed offers a REC control at all.
    #[must_use]
    pub fn supported(&self) -> bool {
        // A recorded day on disk is reachable with no bridge connected.
        self.state != RecState::Unsupported || !self.days.is_empty()
    }

    /// Whether a `trades` pane has anything to cut on right now.
    #[must_use]
    pub fn deal_count_available(&self) -> bool {
        // A resumed file's readings are on the chart before a live reading.
        self.reading.is_some() || self.since_ms.is_some() || !self.loaded_days.is_empty()
    }

    /// The button's own text: `REC`, `REC 2 301 455 · 09:00:00`,
    /// `REC · counter stale 4 s`, `RECORDED · 2026-09-03`.
    #[must_use]
    pub fn button_label(&self) -> String {
        match self.state {
            RecState::Unsupported | RecState::Off => "REC".to_owned(),
            RecState::Recording => match (self.reading, self.since_ms) {
                (Some(reading), Some(since)) => format!(
                    "REC {} · {}",
                    fmt_count(reading),
                    fmt_hms(since, self.tz_minutes)
                ),
                _ => "REC · waiting for the counter".to_owned(),
            },
            RecState::Stale if self.reading == Some(0) => "REC · counter stuck at 0".to_owned(),
            RecState::Stale => format!(
                "REC · counter stale {} s",
                self.counter_age_ms.unwrap_or(0) / 1000
            ),
            RecState::Recorded => format!(
                "RECORDED · {}",
                self.loaded_days.last().map_or("", String::as_str)
            ),
        }
    }

    /// The status bar's cell, or none where there is no REC.
    #[must_use]
    pub fn status_cell(&self) -> Option<String> {
        match self.state {
            RecState::Unsupported => None,
            RecState::Off => Some("REC off".to_owned()),
            RecState::Recording | RecState::Stale => Some(format!(
                "{}{}",
                self.button_label(),
                self.path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|name| format!(" · {}", name.to_string_lossy()))
                    .unwrap_or_default()
            )),
            RecState::Recorded => Some(self.button_label()),
        }
    }

    #[must_use]
    pub fn headline(&self) -> String {
        match self.state {
            RecState::Unsupported => "This source has no deal counter".to_owned(),
            RecState::Off => format!("Not recording {} deals", self.symbol),
            RecState::Recording => format!("Recording {} deals", self.symbol),
            RecState::Stale if self.reading == Some(0) => format!(
                "Recording {} deals — the counter never moved; this broker may not report it",
                self.symbol
            ),
            RecState::Stale => format!("Recording {} deals — the counter stopped", self.symbol),
            RecState::Recorded => format!("{} deals from a recording", self.symbol),
        }
    }
}

/// What the status bar's recording note says for one pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DealChip {
    pub text: String,
    pub hover: String,
    pub tone: RecState,
}

/// The chip for a pane, or none when the pane has nothing to say — a pane
/// not drawing `trades` on a feed that is not recording.
#[must_use]
pub fn chip_for(
    view: &RecordingView,
    pane_kind: impl Into<&'static quantick_engine::bar_registry::BarDefinition>,
    reading_in_pane: bool,
    uncounted_prints: u64,
) -> Option<DealChip> {
    let pane_kind = pane_kind.into();
    let since = view
        .since_ms
        .map(|ms| fmt_hms(ms, view.tz_minutes))
        .unwrap_or_else(|| "—".to_owned());
    let (text, hover) = match view.state {
        RecState::Recording if view.since_ms.is_none() => (
            "recording · waiting for the counter".to_owned(),
            format!(
                "{} is being recorded; no reading has arrived yet this session",
                view.symbol
            ),
        ),
        RecState::Recording => (
            format!("recording · {since} →"),
            format!(
                "{} deals counted since {since} and written to disk; the counter reads \
                 every ~31 s, and the deals of each print in between are estimated",
                view.symbol
            ),
        ),
        RecState::Stale => (
            "recording · counter stale".to_owned(),
            format!(
                "the tape flows but the deal counter has not moved for {} s; prints are still \
                 estimated at the last rate, and have no count after {} min",
                STALE_AFTER_MS / 1000,
                quantick_engine::READING_MAX_AGE_MS / 60_000
            ),
        ),
        RecState::Recorded => (
            format!("recorded · {}", view.loaded_days.join(", ")),
            "the deal counts on this chart come from a recording; nothing is being written"
                .to_owned(),
        ),
        RecState::Off | RecState::Unsupported => {
            if !pane_kind.needs_deal_counter() {
                return None;
            }
            if view.state == RecState::Unsupported {
                // A trades pane on a feed with no counter is a blank chart
                // unless something says why.
                (
                    "no deal count · this source has no deal counter".to_owned(),
                    "trades bars need MetaTrader B3's session deal counter; this feed declares none"
                        .to_owned(),
                )
            } else if view.counter_stale {
                if view.reading == Some(0) {
                    (
                        "no deal count · counter stuck at 0".to_owned(),
                        "the venue's deal counter reads 0 while the tape moves; this broker may \
                         not count, and trades bars cannot cut"
                            .to_owned(),
                    )
                } else {
                    (
                        "counting · counter stale".to_owned(),
                        format!(
                            "the tape flows but the deal counter has not moved for {} s; prints are \
                             still estimated at the last rate, and have no count after {} min",
                            STALE_AFTER_MS / 1000,
                            quantick_engine::READING_MAX_AGE_MS / 60_000
                        ),
                    )
                }
            } else if view.reading.is_some() {
                // Readings cut bars whether or not REC is on; REC adds the file.
                (
                    "counting · not written to disk".to_owned(),
                    "bars are cut from the live counter; press REC to keep them for a restart"
                        .to_owned(),
                )
            } else {
                (
                    "no deal count".to_owned(),
                    "press REC to count from now, or load a recorded day".to_owned(),
                )
            }
        }
    };
    let mut text = text;
    let mut hover = hover;
    if pane_kind.needs_deal_counter() && uncounted_prints > 0 {
        text = format!(
            "{text} · {} prints have no count",
            fmt_count(uncounted_prints)
        );
        hover = format!(
            "{hover}. {} prints came before the first two readings, or more than {} min \
             after the newest one before them, and form no trades bar",
            fmt_count(uncounted_prints),
            quantick_engine::READING_MAX_AGE_MS / 60_000
        );
    }
    if pane_kind.needs_deal_counter() && !reading_in_pane && view.state == RecState::Recording {
        hover = format!("{hover}. No reading has reached this pane yet");
    }
    Some(DealChip {
        text,
        hover,
        tone: view.state,
    })
}

/// `YYYY-MM-DD` of `time_ms` in the display timezone.
#[must_use]
pub fn day_of(time_ms: i64, tz_minutes: i32) -> String {
    CivilDate::from_ms(time_ms, TzOffset::new(tz_minutes)).iso()
}

/// `HH:MM:SS` of `time_ms` in the display timezone.
#[must_use]
pub fn fmt_hms(time_ms: i64, tz_minutes: i32) -> String {
    let (_, _, _, hours, minutes, seconds) =
        civil_utc(time_ms.saturating_add(TzOffset::new(tz_minutes).offset_ms()));
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// `2301455` as `2 301 455`.
#[must_use]
pub fn fmt_count(n: u64) -> String {
    crate::deals::thousands(usize::try_from(n).unwrap_or(usize::MAX))
}

#[cfg(test)]
#[path = "recorder_chip_tests.rs"]
mod chip_tests;

#[cfg(test)]
mod tests {
    use super::*;

    use crate::deals::HEADER;
    use crate::scratch::ScratchDir;

    /// A recording folder of the test's own, gone with the value.
    fn scratch(name: &str) -> ScratchDir {
        ScratchDir::new(&format!("deals-{name}"))
    }

    fn sample(time_ms: i64, session_deals: u64) -> DealSample {
        DealSample {
            time_ms,
            session_deals,
        }
    }

    /// 2026-09-04 02:00:00 UTC: 23:00:00 on the 3rd in UTC-3.
    const LATE_EVENING_BRT_MS: i64 = 1_788_487_200_000;

    /// Two feeds can list one symbol; a tab that switches feed under it gets
    /// a new recorder rather than appending the second feed's counter to the
    /// first one's file.
    /// A recorder still writing says so across a feed reload, which resets
    /// the capabilities until the next hello.
    #[test]
    fn a_reload_that_forgets_the_counter_for_a_moment_keeps_recording() {
        let dir = scratch("reload-state");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_available(true);
        rec.start(LATE_EVENING_BRT_MS);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
        rec.set_available(false);
        assert_eq!(rec.state(None), RecState::Recording);
        rec.stop();
        assert_eq!(rec.state(None), RecState::Unsupported);
    }

    /// A source that declares no counter has nothing to record: a start
    /// reached through the control plane is refused with its reason.
    #[test]
    fn a_start_on_a_source_with_no_counter_is_refused() {
        let dir = scratch("no-counter-start");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_available(false);
        assert!(rec.start(LATE_EVENING_BRT_MS).is_empty());
        assert_eq!(rec.state(None), RecState::Unsupported);
        assert!(rec.view(None).error.is_some());
        assert!(rec.view(None).path.is_none(), "no file was opened");
    }

    /// A reading left over from last night does not name today's file.
    #[test]
    fn a_stale_reading_does_not_name_the_days_file() {
        let dir = scratch("stale-day");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
        // The next morning, 08:50 in UTC-3, REC is pressed by hand.
        let morning = LATE_EVENING_BRT_MS + 9 * 3_600_000 + 50 * 60_000;
        rec.start(morning);
        let view = rec.view(None);
        let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
        assert_eq!(name.to_string_lossy(), "2026-09-04.deals");
    }

    /// Closing a day lists it from what the recorder wrote, and the list
    /// says exactly what a scan that read the file back would.
    #[test]
    fn a_closed_day_is_listed_without_reading_it_back() {
        let dir = scratch("close-cache");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.start(LATE_EVENING_BRT_MS);
        for i in 0..5 {
            rec.observe(sample(LATE_EVENING_BRT_MS + i * 1_000, 10 + i as u64), 0);
        }
        rec.stop();
        let listed = rec.view(None).days.to_vec();
        let mut cold = DayCache::new();
        let scanned = scan_days(dir.path(), "WINV26", &mut cold).to_vec();
        assert_eq!(listed, scanned);
        assert_eq!(listed[0].samples, 5);
    }

    /// The readings a replay puts aside come back whole.
    #[test]
    fn the_stash_round_trips_and_an_empty_one_keeps_what_was_put_aside() {
        let mut rec = DealRecorder::placeholder("WINV26");
        rec.stash(vec![sample(1, 1), sample(2, 2)]);
        // A second replay opened over the first hands in empty panes.
        rec.stash(Vec::new());
        assert_eq!(rec.take_stash(), vec![sample(1, 1), sample(2, 2)]);
        assert!(rec.take_stash().is_empty());
    }

    /// A start refused before the hello does not spend the config's
    /// default: the counter arrives, and the default fires as configured.
    #[test]
    fn a_refused_start_does_not_spend_the_default() {
        let dir = scratch("refused-default");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
        rec.set_available(false);
        assert!(rec.start(LATE_EVENING_BRT_MS).is_empty());
        rec.set_available(true);
        assert!(rec.auto_start_due(), "the default is still to be applied");
    }

    /// A reading that rotates the recording into a day whose file exists
    /// hands that file's readings back, as a start does: the panes hold
    /// what the file holds.
    #[test]
    fn a_rotation_into_an_existing_day_hands_its_readings_back() {
        let dir = scratch("rotate-existing");
        let (mut earlier, _) =
            Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-04", -180).unwrap();
        earlier
            .append(sample(LATE_EVENING_BRT_MS + 4 * 3_600_000, 7), 0)
            .unwrap();
        earlier.flush().unwrap();
        drop(earlier);

        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.start(LATE_EVENING_BRT_MS);
        assert!(rec.observe(sample(LATE_EVENING_BRT_MS, 10), 0).is_empty());
        // 01:00 on the 4th in UTC-3: the next day's file, which exists.
        let resumed = rec.observe(sample(LATE_EVENING_BRT_MS + 2 * 3_600_000, 12), 0);
        assert_eq!(
            resumed,
            vec![sample(LATE_EVENING_BRT_MS + 4 * 3_600_000, 7)]
        );
    }

    /// The day being recorded cannot be loaded as a recorded day: its
    /// readings are on the chart, and "recorded" after a Stop would lie.
    #[test]
    fn the_day_being_recorded_is_not_loadable() {
        let dir = scratch("load-recording-day");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.start(LATE_EVENING_BRT_MS);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), 0);
        rec.stop();
        assert_eq!(rec.view(None).days.len(), 1);
        rec.start(LATE_EVENING_BRT_MS + 1_000);
        assert!(rec.load_day(0).is_empty());
        assert!(rec.view(None).loaded_days.is_empty());
        assert!(rec.view(None).error.is_some());
        assert_eq!(rec.state(None), RecState::Recording);
    }

    /// A reading drained before the default fired — the same frame as the
    /// hello — is the file's first line, not the one a restart starts after.
    #[test]
    fn a_start_writes_the_reading_already_in_hand() {
        let dir = scratch("start-writes-latest");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
        assert!(rec.auto_start_due());
        rec.start(LATE_EVENING_BRT_MS + 20);
        rec.observe(
            sample(LATE_EVENING_BRT_MS + 31_000, 12),
            LATE_EVENING_BRT_MS + 31_000,
        );
        rec.stop();
        let path = dir.path().join("WINV26").join("2026-09-03.deals");
        let file = read_file(&path).unwrap();
        assert_eq!(
            file.samples,
            vec![
                sample(LATE_EVENING_BRT_MS, 10),
                sample(LATE_EVENING_BRT_MS + 31_000, 12)
            ]
        );
    }

    /// A reading stamped behind the file's last line — a bridge restarted
    /// with another clock offset — is written, not skipped: the chart cuts
    /// from it, and the file holds what the chart holds.
    #[test]
    fn a_reading_behind_the_last_line_is_written() {
        let dir = scratch("behind-last");
        let (mut recording, _) =
            Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        recording.append(sample(1_000_000, 10), 0).unwrap();
        recording.append(sample(100_000, 12), 0).unwrap();
        recording.flush().unwrap();
        let file = read_file(&dir.path().join("WINV26").join("2026-09-03.deals")).unwrap();
        assert_eq!(
            file.samples,
            vec![sample(1_000_000, 10), sample(100_000, 12)]
        );
    }

    /// A loaded day beside a moving live counter is a chart counting live:
    /// Off, and the chip says "not written to disk", not "recorded".
    #[test]
    fn a_loaded_day_beside_a_live_counter_is_not_recorded() {
        let dir = scratch("loaded-beside-live");
        let (mut earlier, _) =
            Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        earlier.append(sample(1_788_436_800_000, 10), 0).unwrap();
        earlier.flush().unwrap();
        drop(earlier);
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_available(true);
        assert!(!rec.load_day(0).is_empty());
        assert_eq!(rec.state(None), RecState::Recorded, "nothing live yet");
        rec.observe(sample(LATE_EVENING_BRT_MS, 20), LATE_EVENING_BRT_MS);
        assert_eq!(
            rec.state(Some(LATE_EVENING_BRT_MS + 1_000)),
            RecState::Off,
            "the live counter is what the bars cut from"
        );
        assert_eq!(
            rec.state(Some(LATE_EVENING_BRT_MS + STALE_AFTER_MS + 1)),
            RecState::Recorded,
            "and once it stops, the loaded day is what is on screen"
        );
    }

    /// A reading stamped behind the open file's day stays in the open file:
    /// the day rotates forward only.
    #[test]
    fn the_day_rotates_forward_only() {
        let dir = scratch("forward-only");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        // 01:00 on the 4th in UTC-3 opens the 4th's file.
        let early = LATE_EVENING_BRT_MS + 2 * 3_600_000;
        rec.start(early);
        rec.observe(sample(early, 10), early);
        // A reading stamped an hour behind — the 3rd, 23:00 — lands there.
        rec.observe(sample(LATE_EVENING_BRT_MS, 12), early + 1_000);
        let view = rec.view(None);
        let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
        assert_eq!(name.to_string_lossy(), "2026-09-04.deals");
        assert_eq!(view.written, 2);
    }

    #[test]
    fn a_recorder_is_for_one_feed_and_one_symbol() {
        let dir = scratch("feed-key");
        let rec =
            DealRecorder::new("WINV26", dir.path().to_path_buf(), false).for_feed("metatrader-b3");
        assert!(rec.is_for("metatrader-b3", "WINV26"));
        assert!(!rec.is_for("metatrader-tickmill", "WINV26"));
        assert!(!rec.is_for("metatrader-b3", "WINQ26"));
        assert!(!DealRecorder::placeholder("WINV26").is_for("", "WINV26"));
    }

    /// A restart resumes today's file; Stop afterwards is Off — the chart
    /// keeps counting live — never "recorded", which says nothing is.
    #[test]
    fn a_stop_after_a_resume_is_off_not_recorded() {
        let dir = scratch("resume-stop");
        let day = day_of(LATE_EVENING_BRT_MS, -180);
        let (mut earlier, _) =
            Recording::open(&dir.path().join("WINV26"), "WINV26", &day, -180).unwrap();
        earlier.append(sample(LATE_EVENING_BRT_MS, 10), 0).unwrap();
        earlier.flush().unwrap();
        drop(earlier);

        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        let resumed = rec.start(LATE_EVENING_BRT_MS + 60_000);
        assert_eq!(resumed, vec![sample(LATE_EVENING_BRT_MS, 10)]);
        assert!(
            rec.view(None).loaded_days.is_empty(),
            "a resumed day is not a loaded one"
        );
        assert!(
            rec.view(None).deal_count_available(),
            "its readings are on the chart"
        );
        rec.stop();
        assert_eq!(rec.state(None), RecState::Off);
    }

    /// The display timezone names the day's file when it opens; changing it
    /// while the file is open does not rotate the recording into a second
    /// file for the same session.
    #[test]
    fn a_timezone_change_mid_session_keeps_the_days_file() {
        let dir = scratch("tz-change");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.start(LATE_EVENING_BRT_MS);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
        // The trader switches the view to UTC, where it is already the 4th.
        rec.set_timezone(0);
        rec.observe(
            sample(LATE_EVENING_BRT_MS + 1_000, 12),
            LATE_EVENING_BRT_MS + 1_000,
        );
        let view = rec.view(None);
        let name = view.path.as_ref().and_then(|p| p.file_name()).unwrap();
        assert_eq!(name.to_string_lossy(), "2026-09-03.deals");
        assert_eq!(view.written, 2, "both readings went to the one file");
    }

    /// With no bridge connected — a weekend, the pre-open — a day recorded
    /// earlier is still listed and still opens.
    #[test]
    fn a_recorded_day_opens_with_no_counter_declared() {
        let dir = scratch("offline-day");
        let (mut earlier, _) =
            Recording::open(&dir.path().join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        earlier.append(sample(1_788_436_800_000, 10), 0).unwrap();
        earlier.flush().unwrap();
        drop(earlier);

        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
        rec.set_available(false);
        let view = rec.view(None);
        assert_eq!(view.state, RecState::Unsupported);
        assert!(view.supported(), "the day on disk keeps the control drawn");
        assert_eq!(view.days.len(), 1);
        assert!(!rec.auto_start_due(), "nothing to record without a counter");

        let loaded = rec.load_day(0);
        assert_eq!(loaded, vec![sample(1_788_436_800_000, 10)]);
        assert_eq!(rec.state(None), RecState::Recorded);
    }

    #[test]
    fn counts_and_clocks_read_as_the_mock_writes_them() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(2_301_455), "2 301 455");
        // 2026-09-03 12:00:00 UTC is 09:00:00 in UTC-3.
        assert_eq!(fmt_hms(1_788_436_800_000, -180), "09:00:00");
        assert_eq!(day_of(1_788_436_800_000, -180), "2026-09-03");
        // Two hours after midnight UTC is still the day before in UTC-3.
        assert_eq!(day_of(1_788_487_200_000, -180), "2026-09-03");
        assert_eq!(day_of(1_788_487_200_000, 0), "2026-09-04");
    }

    #[test]
    fn a_file_round_trips_through_the_delta_encoding() {
        let dir = scratch("roundtrip");
        let (mut recording, existing) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        assert!(existing.is_empty());
        let written = [
            sample(1_788_436_967_023, 1_990),
            sample(1_788_436_967_043, 2_003),
            sample(1_788_436_967_100, 2_010),
            // A rollover: the counter went down.
            sample(1_788_436_967_200, 7),
        ];
        for s in written {
            recording.append(s, 0).unwrap();
        }
        recording.flush().unwrap();
        let read = read_file(&recording.path).unwrap();
        assert_eq!(read.symbol, "WINV26");
        assert_eq!(read.day, "2026-09-03");
        assert_eq!(read.samples, written);
        let text = fs::read_to_string(&recording.path).unwrap();
        assert!(
            text.starts_with("# quantick-deals v1 symbol=WINV26 day=2026-09-03 tz_minutes=-180\n")
        );
        assert!(
            text.contains("\n+20 +13\n"),
            "deltas, not absolutes: {text}"
        );
        assert!(
            text.contains("\n+100 -2003\n"),
            "a drop is written as one: {text}"
        );
    }

    #[test]
    fn a_restart_resumes_the_days_file_and_writes_no_line_twice() {
        let dir = scratch("resume");
        let now = 1_788_436_967_023; // 2026-09-03, 09:02:47 UTC-3
        let mut first = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        first.set_timezone(-180);
        first.set_available(true);
        assert!(first.start(now).is_empty(), "nothing recorded yet");
        first.observe(sample(now, 1_990), now);
        first.observe(sample(now + 20, 2_003), now + 20);
        first.stop();

        let mut second = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        second.set_timezone(-180);
        second.set_available(true);
        let resumed = second.start(now + 60_000);
        assert_eq!(resumed, vec![sample(now, 1_990), sample(now + 20, 2_003)]);
        // The feed re-delivers the reading the first run stopped at, then
        // moves on: only the new one reaches the file.
        second.observe(sample(now + 20, 2_003), now + 60_000);
        second.observe(sample(now + 40, 2_011), now + 60_000);
        second.stop();
        let read = read_file(&dir.join("WINV26").join("2026-09-03.deals")).unwrap();
        assert_eq!(
            read.samples,
            vec![
                sample(now, 1_990),
                sample(now + 20, 2_003),
                sample(now + 40, 2_011)
            ]
        );
    }

    #[test]
    fn the_scan_lists_days_with_their_coverage() {
        let dir = scratch("scan");
        let day1 = 1_788_436_800_000; // 2026-09-03 09:00:00 UTC-3
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        rec.set_available(true);
        rec.start(day1);
        rec.observe(sample(day1, 12), day1);
        rec.observe(sample(day1 + 33_903_000, 5_821_205), day1);
        // Midnight passes in the display timezone: a new file.
        let day2 = day1 + 86_400_000 + 3_600_000;
        rec.observe(sample(day2, 400_000), day2);
        rec.observe(sample(day2 + 1_000, 400_100), day2);
        rec.stop();

        let view = rec.view(None);
        let days = &view.days;
        assert_eq!(days.len(), 2, "{days:?}");
        assert_eq!(days[0].day, "2026-09-03");
        assert!(days[0].started_at_open());
        assert_eq!(
            days[0].coverage(-180),
            "09:00:00 – 18:25:03 · 5 821 205 deals"
        );
        assert_eq!(days[0].label(-180), "from open");
        assert_eq!(days[1].day, "2026-09-04");
        assert_eq!(days[1].label(-180), "from 10:00:00");

        let loaded = rec.load_day(0);
        assert_eq!(loaded.len(), 2);
        let view = rec.view(None);
        assert_eq!(view.state, RecState::Recorded);
        assert_eq!(view.button_label(), "RECORDED · 2026-09-03");
    }

    #[test]
    fn the_default_starts_once_and_a_hand_that_stopped_it_is_respected() {
        let dir = scratch("default");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
        assert!(!rec.auto_start_due(), "not before the feed can count");
        rec.set_available(true);
        assert!(rec.auto_start_due());
        rec.start(0);
        assert_eq!(rec.state(None), RecState::Recording);
        assert!(!rec.auto_start_due());
        rec.stop();
        assert!(
            !rec.auto_start_due(),
            "stopped by a hand: the default does not restart it"
        );
    }

    /// The drain's tick waits for the counter, starts the default once, and
    /// hands back what a resumed day held.
    #[test]
    fn the_tick_starts_the_default_once_the_feed_can_count() {
        let dir = scratch("tick");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), true);
        assert!(rec.tick(false, LATE_EVENING_BRT_MS).is_empty());
        assert_eq!(rec.state(None), RecState::Unsupported);
        rec.observe(sample(LATE_EVENING_BRT_MS, 10), LATE_EVENING_BRT_MS);
        rec.tick(true, LATE_EVENING_BRT_MS);
        assert_eq!(rec.state(None), RecState::Recording);
        rec.stop();
        rec.tick(true, LATE_EVENING_BRT_MS + 1_000);
        assert_eq!(rec.state(None), RecState::Off, "the default fires once");
        let resumed = rec.tick(true, LATE_EVENING_BRT_MS + 2_000);
        assert!(resumed.is_empty(), "nothing started, nothing resumed");
    }

    /// A replay holds no REC control and wears the no-count chip; the live
    /// market gets its view back when the replay goes.
    #[test]
    fn a_replay_withholds_the_live_view_and_dims_the_chip() {
        let dir = scratch("replay-views");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        assert_eq!(rec.live_view(false, None), None, "no counter, no day");
        rec.set_available(true);
        assert_eq!(rec.live_view(false, None), Some(rec.view(None)));
        assert_eq!(rec.live_view(true, None), None);
        rec.start(LATE_EVENING_BRT_MS);
        assert_eq!(rec.chip_view(false, None), rec.view(None));
        let chip = rec.chip_view(true, None);
        assert_eq!(chip.state, RecState::Unsupported);
        assert!(chip.loaded_days.is_empty());
    }

    #[test]
    fn checked_start_names_an_unavailable_counter_instead_of_reporting_success() {
        let dir = scratch("checked-unavailable");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);

        assert_eq!(
            rec.start_checked(0),
            Err(DealRecordingError::CounterUnavailable)
        );
        assert_eq!(rec.state(None), RecState::Unsupported);
    }

    #[test]
    fn the_states_say_what_every_surface_says() {
        let dir = scratch("states");
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_timezone(-180);
        assert_eq!(rec.state(None), RecState::Unsupported);
        assert_eq!(rec.view(None).status_cell(), None);
        rec.set_available(true);
        assert_eq!(rec.state(None), RecState::Off);
        assert_eq!(rec.view(None).button_label(), "REC");
        // Readings arrive before a hand presses REC: counted, not written.
        let open = 1_788_436_800_000; // 09:00:00 in UTC-3
        rec.observe(sample(open, 2_000_000), 1_000);
        assert_eq!(rec.view(Some(open)).state, RecState::Off);
        assert!(rec.view(None).first_reading_ms == Some(open));
        assert!(rec.view(None).since_ms.is_none(), "nothing written yet");
        rec.start(open + 12_960_000); // 12:36
        assert_eq!(
            rec.view(None).button_label(),
            "REC · waiting for the counter",
            "started, but no reading has been written yet"
        );
        let pressed = open + 12_960_000;
        rec.observe(sample(pressed, 2_301_455), 2_000);
        let view = rec.view(Some(pressed + 100));
        assert_eq!(view.state, RecState::Recording);
        assert_eq!(
            view.button_label(),
            "REC 2 301 455 · 12:36:00",
            "since is where the file starts, not the first reading of the run"
        );
        assert_eq!(view.first_reading_ms, Some(open));
        assert!(view.status_cell().unwrap().ends_with("2026-09-03.deals"));
        // The tape kept printing four seconds past the newest reading.
        let view = rec.view(Some(pressed + STALE_AFTER_MS));
        assert_eq!(view.state, RecState::Stale);
        assert_eq!(view.button_label(), "REC · counter stale 90 s");
        // A quiet tape is not a stale counter.
        assert_eq!(rec.state(Some(pressed + 900)), RecState::Recording);
        assert_eq!(rec.state(None), RecState::Recording);
        rec.stop();
        assert_eq!(rec.state(Some(pressed + STALE_AFTER_MS)), RecState::Off);
    }

    /// A header write that failed leaves an empty file; a day that never
    /// printed leaves a header-only file. The first is fresh again, the
    /// second keeps its one header.
    #[test]
    fn an_empty_file_is_fresh_and_a_header_only_file_keeps_one_header() {
        let dir = scratch("empty");
        fs::create_dir_all(dir.join("WINV26")).unwrap();
        let path = dir.join("WINV26").join("2026-09-03.deals");
        fs::write(&path, "").unwrap();
        let (recording, existing) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        assert!(existing.is_empty());
        drop(recording);
        let (recording, _) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        drop(recording);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(HEADER).count(), 1, "{text}");
    }

    /// A crash in the middle of the header leaves an unterminated first
    /// line: the reader keeps nothing, the writer cuts it away and starts
    /// the day with one whole header, never none.
    /// A header cut before its fields — `# quantick-de` — is not a bad
    /// header the day refuses to open on; it is nothing, and the day starts
    /// over with one whole header.
    #[test]
    fn a_header_torn_before_its_fields_starts_the_day_over() {
        let dir = scratch("torn-prefix");
        fs::create_dir_all(dir.join("WINV26")).unwrap();
        let path = dir.join("WINV26").join("2026-09-03.deals");
        fs::write(&path, "# quantick-de").unwrap();
        let (mut recording, existing) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        assert!(existing.is_empty());
        recording.append(sample(100, 10), 0).unwrap();
        recording.flush().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(HEADER).count(), 1, "{text}");
        assert!(text.starts_with(HEADER), "{text}");
        assert_eq!(read_file(&path).unwrap().samples, vec![sample(100, 10)]);
    }

    #[test]
    fn a_torn_header_resumes_with_one_whole_header() {
        let dir = scratch("torn-header");
        fs::create_dir_all(dir.join("WINV26")).unwrap();
        let path = dir.join("WINV26").join("2026-09-03.deals");
        fs::write(&path, "# quantick-deals v1 symbol=WINV26 day=2026-09-0").unwrap();
        let (mut recording, existing) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        assert!(existing.is_empty());
        recording.append(sample(100, 10), 0).unwrap();
        recording.flush().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(HEADER).count(), 1, "{text}");
        assert!(
            text.ends_with(
                "
100 10
"
            ),
            "{text}"
        );
        assert_eq!(read_file(&path).unwrap().samples, vec![sample(100, 10)]);
    }

    #[test]
    fn the_hook_reads_three_words_and_nothing_else() {
        assert_eq!(RecordingHook::parse(Some("on")), Some(RecordingHook::On));
        assert_eq!(RecordingHook::parse(Some("off")), Some(RecordingHook::Off));
        assert_eq!(
            RecordingHook::parse(Some("menu")),
            Some(RecordingHook::Menu)
        );
        assert_eq!(RecordingHook::parse(Some("yes")), None);
        assert_eq!(RecordingHook::parse(None), None);
        assert_eq!(RecordingHook::Menu.default_override(), None);
        assert_eq!(RecordingHook::Off.default_override(), Some(false));
    }

    #[test]
    fn a_broken_file_is_refused_with_its_line_named() {
        let dir = scratch("broken");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.deals");
        fs::write(
            &path,
            "# quantick-deals v1 symbol=X day=2026-01-01\n+5 +1\n",
        )
        .unwrap();
        let error = read_file(&path).unwrap_err().to_string();
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("before any absolute line"), "{error}");
    }

    /// A crash mid-write leaves a torn last line. The file reads back to
    /// the line before it, and a writer that resumes cuts the tail away so
    /// the next line lands after a complete one.
    #[test]
    fn a_torn_last_line_is_cut_away_rather_than_refusing_the_day() {
        let dir = scratch("torn");
        fs::create_dir_all(dir.join("WINV26")).unwrap();
        let path = dir.join("WINV26").join("2026-09-03.deals");
        fs::write(
            &path,
            "# quantick-deals v1 symbol=WINV26 day=2026-09-03 tz_minutes=-180\n100 10\n+20 +5\n+3",
        )
        .unwrap();
        let file = read_file(&path).unwrap();
        assert_eq!(file.samples, vec![sample(100, 10), sample(120, 15)]);
        let (mut recording, existing) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        assert_eq!(existing.len(), 2);
        recording.append(sample(140, 21), 0).unwrap();
        recording.flush().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("+20 +5\n+20 +6\n"), "{text}");
    }

    /// Ticks share milliseconds across poll rounds, so two readings can
    /// carry one time. The live chart joined prints to both; the file keeps
    /// both, and the exact reading a resumed day re-delivers is kept once.
    #[test]
    fn two_readings_at_one_millisecond_are_both_written() {
        let dir = scratch("same-ms");
        let (mut recording, _) =
            Recording::open(&dir.join("WINV26"), "WINV26", "2026-09-03", -180).unwrap();
        recording.append(sample(100, 10), 0).unwrap();
        recording.append(sample(100, 10), 0).unwrap();
        recording.append(sample(100, 13), 0).unwrap();
        recording.append(sample(90, 20), 0).unwrap();
        recording.flush().unwrap();
        let read = read_file(&recording.path).unwrap();
        // The older reading is written too: the chart holds it, and the file
        // holds what the chart cut from, in arrival order.
        assert_eq!(
            read.samples,
            vec![sample(100, 10), sample(100, 13), sample(90, 20)]
        );
    }

    /// A file that cannot be opened is reported once, not retried on every
    /// reading — fifty rescans a second on the UI thread is a frozen chart.
    #[test]
    fn a_failed_open_is_not_retried_per_reading() {
        let dir = scratch("locked");
        // The symbol's folder is a file, so the folder cannot be created.
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("WINV26"), "not a folder").unwrap();
        let mut rec = DealRecorder::new("WINV26", dir.path().to_path_buf(), false);
        rec.set_available(true);
        rec.start(1_788_436_800_000);
        let first = rec
            .view(None)
            .error
            .clone()
            .expect("the open failed and said so");
        assert_eq!(rec.state(None), RecState::Off, "not recording, and says so");
        rec.observe(sample(1_788_436_800_000, 1), 0);
        rec.observe(sample(1_788_436_800_020, 2), 0);
        assert_eq!(rec.view(None).error, Some(first));
        assert!(rec.view(None).path.is_none());
        assert_eq!(
            rec.state(Some(1_788_436_800_020 + STALE_AFTER_MS)),
            RecState::Off
        );
    }
}
