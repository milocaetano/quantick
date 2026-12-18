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

/// The directory under the cockpit home when nothing overrides it.
pub const DEALS_DIR: &str = "deals";

/// Where recordings go this run: the operator's one-run override
/// (`QUANTICK_DEALS_DIR`, read by the window), then the configured folder,
/// then [`DEALS_DIR`] under the cockpit home, then [`DEALS_DIR`] relative to
/// the launch directory for a run with no home. Blank values do not count.
/// `home` is asked only when nothing before it answers.
#[must_use]
pub fn resolve_dir(
    explicit: Option<&str>,
    configured: Option<&str>,
    home: impl FnOnce() -> Option<PathBuf>,
) -> PathBuf {
    fn given(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    if let Some(dir) = given(explicit).or_else(|| given(configured)) {
        return PathBuf::from(dir);
    }
    home().map_or_else(|| PathBuf::from(DEALS_DIR), |home| home.join(DEALS_DIR))
}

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
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DealRecordingError {
    #[error("the recorder is not configured for this market yet")]
    NotConfigured,
    #[error("this source declares no deal counter; nothing to record")]
    CounterUnavailable,
    #[error("no recorded day exists at index {0}")]
    UnknownDay(usize),
    #[error("{0} is the day being recorded; its readings are already on the chart")]
    ActiveDay(String),
    #[error("{0}")]
    Storage(String),
}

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
#[path = "recorder_tests.rs"]
mod recorder_tests;
