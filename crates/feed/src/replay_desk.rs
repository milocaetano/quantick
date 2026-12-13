//! The **Get data** tab's model: the symbol, the days picked, the download in
//! flight and what it landed. `crates/ui-egui`'s `replay_get_data` paints it.
//!
//! The calendar's empty days are dead on arrival: the provider is asked what it
//! holds before the trader clicks, so a holiday cannot be chosen and then fail.
//! Several days download one at a time, oldest first, past the ones already on
//! disk; [`quantick_replay::download_selection`] decides that, and nothing several
//! days fetch is opened on the chart.
//!
//! [`SessionLoader`] is the **My sessions** half's: it reads the picked
//! recording off disk on its own thread and hands it over once.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use quantick_replay::download_selection::{
    DayBeforeTarget, DownloadDays, parse_day, size_label, tape_bytes,
};
use quantick_replay::{Library, ParseOptions, Session, SessionError};

use crate::config::ProviderKind;
use crate::replay_download::{
    self, DEFAULT_CONTEXT_SESSIONS, DEFAULT_JOIN_DAY_BEFORE, DownloadError, DownloadEvent,
    DownloadJob, DownloadRequest, Mt5SessionSource, SessionSource,
};

/// Context choices offered. A week is the default; the ends are there because
/// "just yesterday" and "the whole fortnight" are both real ways to prepare.
pub const CONTEXT_CHOICES: [u32; 5] = [1, 3, 5, 10, 20];

/// Broker clocks a trader can state, when the provider cannot measure one.
///
/// Whole hours only, and only the ones a retail terminal is actually set to.
/// B3 brokers run at −03:00; the MetaQuotes demo servers and most European
/// brokers at +02:00/+03:00.
pub const BROKER_CLOCKS: [(i32, &str); 7] = [
    (-3 * 3600, "-03:00"),
    (-5 * 3600, "-05:00"),
    (0, "UTC"),
    (3600, "+01:00"),
    (2 * 3600, "+02:00"),
    (3 * 3600, "+03:00"),
    (8 * 3600, "+08:00"),
];

/// The month the calendar sits on before anything has been looked up.
///
/// It is never shown: the calendar only draws once a look-up has answered,
/// and the answer moves it to the newest month that has data — which is where
/// the trader wanted to be. A placeholder rather than "today" because this
/// panel owns no clock, and reading one here would be the only wall-clock read
/// on the path.
pub const PLACEHOLDER_MONTH: (i64, u32) = (1970, 1);

/// What the panel asks the browser to do.
pub enum GetDataAction {
    /// A download finished and wrote this tape; rescan and select it.
    ///
    /// Always the day the trader asked for, never the day before it: the
    /// second tape is fetched for the chart, not to be selected in its place.
    Downloaded(PathBuf),
    /// One day of a several-day download landed: rescan, select nothing.
    Fetched,
}

/// How the second half of a two-day download is going.
///
/// Kept apart from [`Phase`], which speaks for the day the trader asked for.
/// That day is already on disk by the time any of this happens, and nothing
/// here may take it away from them: a refusal is a note beside a finished
/// download, never a failed one.
pub enum DayBeforeStage {
    /// Fetching this day's tape.
    Running {
        /// The day being fetched, `YYYY-MM-DD`.
        day: String,
        /// Prints written so far.
        ticks: u64,
    },
    /// It landed.
    Done {
        /// The day that landed.
        day: String,
        /// How many prints it holds.
        ticks: u64,
    },
    /// It did not, and the chosen day is untouched.
    Failed {
        /// The day that was refused.
        day: String,
        /// What the provider said, in the trader's terms.
        headline: String,
    },
}

/// How far along a request is.
pub enum Phase {
    /// Nothing asked yet.
    Idle,
    /// Asking the provider which days it holds.
    Probing,
    /// Downloading, with prints written so far.
    Running { ticks: u64 },
    /// Finished; the tape is on disk.
    Finished {
        ticks: u64,
        sessions: u32,
        complete: bool,
    },
    /// Refused or failed, with the one thing to do about it.
    Failed {
        headline: String,
        fix: Option<String>,
    },
}

/// State of the Get data tab.
pub struct GetDataPanel {
    pub symbol: String,
    /// The month the calendar is showing, as `(year, month)`.
    pub month: (i64, u32),
    /// The days picked (exactly one is a single-day download), the days on
    /// disk, and the several-day download asked for last.
    pub days: DownloadDays,
    pub context_sessions: u32,
    /// Days the provider says it holds, or `None` before it was asked.
    ///
    /// A set, not a list: the calendar asks "is this day held?" once per cell
    /// per frame, and a linear scan of four months of days would be ~3,700
    /// string comparisons every frame to draw thirty-one numbers. Ordered
    /// rather than hashed, following the repo's rule for anything whose
    /// iteration can reach what is drawn.
    pub available: Option<BTreeSet<String>>,
    /// The symbol `available` was measured for, so a retyped symbol invalidates
    /// the calendar instead of quietly showing another instrument's days.
    pub available_for: String,
    pub job: Option<DownloadJob>,
    pub phase: Phase,
    /// The broker clock the trader stated, once the provider said it could not
    /// measure one. `None` means the provider is still doing the measuring.
    pub declared_clock: Option<i32>,
    /// Whether to show the clock control at all. Raised only after a request
    /// failed for want of one — nobody should have to think about broker
    /// timezones until the machine admits it cannot work one out.
    pub clock_needed: bool,
    /// Whether the day before the chosen one is fetched with it.
    ///
    /// A mirror of the browser's setting, refreshed on every draw: the
    /// browser owns the choice — the session list draws the same one — and
    /// this panel needs it in hand when a download finishes, which is frames
    /// after the tick was drawn.
    pub day_before: bool,
    /// Which day a download would fetch behind the chosen one, resolved once
    /// per frame in [`Self::pump`] while the library is in hand.
    ///
    /// Resolved there rather than at the moment it is needed because that
    /// moment — folding a finished download — has neither the library nor the
    /// folder, and re-deriving it from the broker's day list alone is how the
    /// panel came to re-export a tape the trader already had.
    pub day_before_target: Option<DayBeforeTarget>,
    /// The second half of a two-day download, once the first has landed.
    pub day_before_stage: Option<DayBeforeStage>,
    /// The folder the request in flight is writing into.
    ///
    /// Captured when the request was made, never read again from the field:
    /// the replay folder is a text box the trader can edit while a download
    /// runs, and the two tapes of one join have to land in the same folder or
    /// the join finds nothing beside the day it was made for.
    pub request_out_dir: Option<PathBuf>,
    /// A *day before* tick made on this tab, waiting for the browser that owns
    /// the setting to pick it up.
    ///
    /// A field rather than a return value: a tick and a finished download can
    /// land in the same frame, and only one action can be returned. The tape
    /// wins that race, so the tick has to survive it somewhere.
    pub day_before_change: Option<bool>,
    /// The chosen day's tape, held while the day before it is fetched.
    ///
    /// The browser is handed one finished download, not two: it rescans and
    /// selects the day the trader asked for, once everything that day needs is
    /// on disk.
    pub pending_tape: Option<PathBuf>,
    /// The day to fetch as soon as the finished job has been cleared away.
    ///
    /// Set while folding a `Done` event and acted on by the drain: starting a
    /// job mid-drain would have it thrown out as the finished one's remains.
    pub chain_day: Option<String>,
    /// Who serves downloads for this panel.
    ///
    /// Held rather than built per request, so the panel can answer *whose*
    /// instruments it is able to fetch — the interface has to know that before
    /// it offers a contract to click, not after the download refuses.
    pub source: Box<dyn SessionSource>,
}

impl GetDataPanel {
    /// An empty panel, opening on the current month. `shelf` is the folder the
    /// bridge keeps its files on.
    #[must_use]
    pub fn new(shelf: Option<&Path>) -> Self {
        Self {
            symbol: String::new(),
            month: PLACEHOLDER_MONTH,
            days: DownloadDays::default(),
            context_sessions: DEFAULT_CONTEXT_SESSIONS,
            available: None,
            available_for: String::new(),
            job: None,
            phase: Phase::Idle,
            declared_clock: None,
            clock_needed: false,
            // Overwritten by the browser on every draw; this is only what the
            // panel believes before it has been drawn once.
            day_before: DEFAULT_JOIN_DAY_BEFORE,
            day_before_target: None,
            day_before_stage: None,
            request_out_dir: None,
            day_before_change: None,
            pending_tape: None,
            chain_day: None,
            // The interpreter is the bridge's default, which already falls
            // back from `python` to `py`. A machine that can stream
            // MetaTrader can download from it.
            source: Box::new(Mt5SessionSource::new("python", shelf)),
        }
    }

    /// The provider whose instruments this panel can actually fetch.
    #[must_use]
    pub fn provider(&self) -> ProviderKind {
        self.source.provider()
    }

    /// Type a symbol into the field, as the keyboard would.
    pub fn set_symbol(&mut self, symbol: &str) {
        self.symbol = symbol.to_string();
    }

    /// The trader just arrived on this tab: put the chart's own instrument in
    /// the field and ask the terminal what it holds, unless something is
    /// already showing or running.
    ///
    /// "Which days can I get?" is the only reason to open this tab, so asking
    /// it is the tab's job, not a button the trader must find first. Repeat
    /// arrivals are free: a calendar already answered for this symbol is left
    /// alone, so switching between the two halves never re-runs the look-up.
    pub fn arrive(&mut self, out_dir: &str, chart_symbol: Option<&str>) {
        if self.on_arrival(chart_symbol) {
            self.probe(out_dir);
        }
    }

    /// What arriving means, decided without touching a process: adopt the
    /// chart's instrument when the field is empty, and answer whether the
    /// terminal is worth asking.
    ///
    /// Split from [`Self::arrive`] so every one of these refusals is reachable
    /// from a test with no MetaTrader, no Python and no network — the same
    /// reason [`Self::absorb`] is split from the channel drain.
    pub fn on_arrival(&mut self, chart_symbol: Option<&str>) -> bool {
        if self.symbol.trim().is_empty()
            && let Some(symbol) = chart_symbol.map(str::trim).filter(|s| !s.is_empty())
        {
            self.symbol = symbol.to_string();
        }
        if self.is_busy() || self.symbol.trim().is_empty() {
            return false;
        }
        // A calendar already measured for this symbol is the answer; switching
        // between the two halves of the browser must not re-run the look-up.
        // A stale one — measured for another symbol — is exactly the case
        // worth re-asking, and the only one.
        if self.available.is_some() && self.symbol.trim() == self.available_for {
            return false;
        }
        // A refusal is not retried on arrival: the trader is reading the
        // reason, and hammering the terminal would only replace it with itself.
        !matches!(self.phase, Phase::Failed { .. })
    }

    /// Put `symbol` in the field and ask for its days at once — what clicking
    /// one of the offered contracts means.
    ///
    /// Refused while the terminal is busy, as the view's chips are.
    pub fn pick_symbol(&mut self, symbol: &str, out_dir: &str) {
        if self.is_busy() {
            return;
        }
        self.adopt_pick(symbol);
        self.probe(out_dir);
    }

    /// What a pick changes, decided without touching a process — split out for
    /// the same reason [`Self::on_arrival`] is: the state a click produces has
    /// to be reachable from a test with no MetaTrader behind it.
    pub fn adopt_pick(&mut self, symbol: &str) {
        self.symbol = symbol.to_string();
        // Another contract's days are not this one's; the calendar answers
        // again before anything can be downloaded.
        self.days.selection.clear();
        // A pick is an explicit ask, so it clears a previous refusal rather
        // than being blocked by it.
        self.phase = Phase::Idle;
    }

    /// Whether a download or probe is running.
    ///
    /// The second half of a two-day download counts: the tab's spinner and the
    /// disabled Download button both mean "the provider is still working", and
    /// the day before is the provider still working.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Probing | Phase::Running { .. })
            || matches!(self.day_before_stage, Some(DayBeforeStage::Running { .. }))
            || (self.days.batch().is_some() && self.job.is_some())
    }

    /// Which day sits behind the chosen one, and whether it is already here.
    ///
    /// `None` when the trader did not ask for it, when no day is picked, when
    /// the look-up has not answered, or when the broker holds nothing earlier.
    pub fn resolve_day_before(&self) -> Option<DayBeforeTarget> {
        self.days
            .day_before_target(self.day_before, self.available.as_ref())
    }

    /// The day to *download* after the chosen one: the target above, unless
    /// the folder already holds it.
    pub fn day_before_to_fetch(&self) -> Option<String> {
        self.day_before_target
            .as_ref()
            .and_then(DayBeforeTarget::to_fetch)
    }

    /// Drain whatever the running job has said since the last frame.
    ///
    /// Non-blocking by construction: the download runs on its own thread and
    /// this only ever reads what has already arrived, so a busy export cannot
    /// cost a frame.
    pub fn poll(&mut self) -> Option<GetDataAction> {
        let job = self.job.as_ref()?;
        let mut action = None;
        let mut ended = false;
        let mut absorbed = Vec::new();
        loop {
            match job.events.try_recv() {
                Ok(event) => absorbed.push(event),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
        let disconnected = ended;
        for event in absorbed {
            if let Some(finished) = self.absorb(event) {
                action = Some(finished);
                // A day of several waits for its worker to end: the next one
                // starts only once nothing else talks to the terminal.
                ended |= self.days.batch().is_none();
            } else if !self.is_busy() {
                ended = true;
            }
        }
        // The worker is gone and never said why. Say so rather than leaving a
        // spinner turning forever.
        if disconnected && matches!(self.phase, Phase::Probing | Phase::Running { .. }) {
            self.phase = Phase::Failed {
                headline: "the download stopped without finishing".to_string(),
                fix: Some(
                    "Check the MetaTrader 5 terminal is still open, then try again.".to_string(),
                ),
            };
        }
        // The second half's worker is gone without a word — cancelled, killed,
        // or dead. The day the trader actually asked for is already on disk,
        // and it must reach the browser: stranding `pending_tape` here would
        // leave them with a downloaded day the session list never scanned,
        // which looks exactly like a download that did nothing.
        if disconnected
            && let Some(DayBeforeStage::Running { day, .. }) = self.day_before_stage.as_ref()
        {
            let day = day.clone();
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_DAY_BEFORE_STOPPED",
                day = day.as_str(),
                "the day before stopped before finishing; the chosen day is on disk"
            );
            self.day_before_stage = Some(DayBeforeStage::Failed {
                day,
                headline: "it stopped before finishing".to_string(),
            });
            action = action.or_else(|| self.pending_tape.take().map(GetDataAction::Downloaded));
        }
        if disconnected && self.days.running().is_some() {
            let stopped = "it stopped before finishing".to_string();
            self.days.refuse(stopped, None, false);
        }
        if ended {
            self.job = None;
        }
        // Only now. `start_day_before` installs a job, and the drain above
        // would otherwise throw it away as the finished one's remains.
        if let Some(day) = self.chain_day.take() {
            action = action.or_else(|| self.start_day_before(&day));
        }
        self.next_batch_day();
        action
    }

    /// Fold one event into the panel's state.
    ///
    /// Split out from the channel drain so every state this interface can be
    /// in is reachable from a test with no process, no MetaTrader and no
    /// network — which is the only way the failure paths get exercised at all.
    pub fn absorb(&mut self, event: DownloadEvent) -> Option<GetDataAction> {
        if matches!(self.day_before_stage, Some(DayBeforeStage::Running { .. })) {
            return self.absorb_day_before(event);
        }
        if self.days.batch().is_some() {
            return self.absorb_batch(event);
        }
        match event {
            DownloadEvent::DaysAvailable { symbol, days } => {
                if let Some(newest) = days.last().and_then(|d| parse_day(d)) {
                    self.month = (newest.0, newest.1);
                }
                self.available_for = symbol;
                self.available = Some(days.into_iter().collect());
                self.phase = Phase::Idle;
                None
            }
            DownloadEvent::Progress { ticks } | DownloadEvent::TapeWritten { ticks, .. } => {
                self.phase = Phase::Running { ticks };
                None
            }
            DownloadEvent::ContextWritten { sessions, complete } => {
                let ticks = match self.phase {
                    Phase::Running { ticks } => ticks,
                    _ => 0,
                };
                self.phase = Phase::Finished {
                    ticks,
                    sessions,
                    complete,
                };
                None
            }
            DownloadEvent::Done { tape } => {
                if let Phase::Running { ticks } = self.phase {
                    self.phase = Phase::Finished {
                        ticks,
                        sessions: 0,
                        complete: true,
                    };
                }
                // The trader's day is on disk. When they asked for the day
                // before it as well, that is fetched behind this one and the
                // browser hears about the pair together — a rescan in the
                // middle would land them on a chart missing half of what is
                // still coming.
                if let Some(day) = self.day_before_to_fetch() {
                    self.pending_tape = Some(tape);
                    self.chain_day = Some(day);
                    return None;
                }
                Some(GetDataAction::Downloaded(tape))
            }
            DownloadEvent::Failed { headline, fix } => {
                let fix = self.answer_clock(&headline, fix, "look up the days again");
                self.phase = Phase::Failed { headline, fix };
                None
            }
        }
    }

    /// Fold one event from the second half of a two-day download.
    ///
    /// Every ending hands the browser the *chosen* day's tape, because that is
    /// the download that finished; whether the day before it came too is said
    /// beside it rather than by succeeding or failing.
    pub fn absorb_day_before(&mut self, event: DownloadEvent) -> Option<GetDataAction> {
        let Some(DayBeforeStage::Running { day, ticks }) = self.day_before_stage.as_ref() else {
            return None;
        };
        let (day, ticks) = (day.clone(), *ticks);
        match event {
            DownloadEvent::Progress { ticks } | DownloadEvent::TapeWritten { ticks, .. } => {
                self.day_before_stage = Some(DayBeforeStage::Running { day, ticks });
                None
            }
            DownloadEvent::Done { .. } => {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "REPLAY_DAY_BEFORE_DOWNLOADED",
                    symbol = self.symbol.trim(),
                    day = day.as_str(),
                    ticks,
                    "the day before the chosen session is on disk"
                );
                self.day_before_stage = Some(DayBeforeStage::Done { day, ticks });
                self.pending_tape.take().map(GetDataAction::Downloaded)
            }
            DownloadEvent::Failed { headline, .. } => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "REPLAY_DAY_BEFORE_REFUSED",
                    symbol = self.symbol.trim(),
                    day = day.as_str(),
                    detail = headline.as_str(),
                    "the day before could not be fetched; the chosen day is unaffected"
                );
                self.day_before_stage = Some(DayBeforeStage::Failed { day, headline });
                self.pending_tape.take().map(GetDataAction::Downloaded)
            }
            // The second half asks for neither a run-up nor a day list, so
            // nothing it could say about them is about this download.
            DownloadEvent::ContextWritten { .. } | DownloadEvent::DaysAvailable { .. } => None,
        }
    }

    /// Fold one event of a several-day download into its running row. A
    /// landed day only asks for a rescan: nothing several days fetch is
    /// selected or opened, and a refusal leaves the next day to be asked for.
    pub fn absorb_batch(&mut self, event: DownloadEvent) -> Option<GetDataAction> {
        self.days.running()?;
        let every_day = event.refuses_every_day();
        match event {
            DownloadEvent::Progress { ticks } | DownloadEvent::TapeWritten { ticks, .. } => {
                self.days.progress(ticks);
            }
            DownloadEvent::Done { .. } => {
                self.days.finish();
                return Some(GetDataAction::Fetched);
            }
            DownloadEvent::Failed { headline, fix } => {
                // A look-up clears the picks; Download asks again for them.
                let fix = self.answer_clock(&headline, fix, "press Download again");
                self.days.refuse(headline, fix, every_day);
            }
            DownloadEvent::ContextWritten { sessions, .. } => self.days.run_up(sessions),
            DownloadEvent::DaysAvailable { .. } => {}
        }
        None
    }

    /// The one failure the trader can answer here rather than in a terminal:
    /// an unknown broker clock raises the control, and the fix points at it
    /// instead of at a command-line flag they have nowhere to type.
    pub fn answer_clock(
        &mut self,
        headline: &str,
        fix: Option<String>,
        then: &str,
    ) -> Option<String> {
        if !headline.contains("clock offset") {
            return fix;
        }
        self.clock_needed = true;
        self.declared_clock = self.declared_clock.or(Some(BROKER_CLOCKS[0].0));
        Some(format!("Pick the broker clock above, then {then}."))
    }

    /// Start the oldest waiting day of a several-day download, once no job
    /// is in flight. A day the provider cannot even be launched for is
    /// refused on the spot and the next one asked for.
    pub fn next_batch_day(&mut self) {
        if self.job.is_some() {
            return;
        }
        while let Some((day, template)) = self.days.begin_next() {
            let Err(e) = self.launch(&DownloadRequest::for_day(&template, day)) else {
                return;
            };
            // No interpreter or no exporter: every later day would say so too.
            self.days.refuse(e.to_string(), Some(e.advice()), true);
        }
    }

    /// Start the second half of a two-day download.
    ///
    /// Deliberately not [`Self::start`]: that one owns [`Self::phase`], and
    /// the chosen day's finished summary has to survive this. A provider that
    /// cannot even be launched for the second day hands the first one over at
    /// once, with the reason kept beside it.
    pub fn start_day_before(&mut self, day: &str) -> Option<GetDataAction> {
        // The folder the chosen day went into, not the one the field holds
        // now. A trader who edits the path mid-download would otherwise get
        // the two tapes of one join in two folders, and both reported as
        // downloaded.
        let Some(out_dir) = self.request_out_dir.clone() else {
            return self.pending_tape.take().map(GetDataAction::Downloaded);
        };
        // No run-up of its own: the candles in front of the chosen day
        // already reach back over this one, and a second copy would be the
        // same minutes downloaded twice.
        let request = self.request(Some(day.to_string()), 0, out_dir);
        match replay_download::run(self.source.as_ref(), &request) {
            Ok(job) => {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "REPLAY_DAY_BEFORE_STARTED",
                    source = self.source.label().as_str(),
                    symbol = request.symbol.as_str(),
                    day,
                    "fetching the day before the chosen session"
                );
                self.job = Some(job);
                self.day_before_stage = Some(DayBeforeStage::Running {
                    day: day.to_string(),
                    ticks: 0,
                });
                None
            }
            Err(e) => {
                self.day_before_stage = Some(DayBeforeStage::Failed {
                    day: day.to_string(),
                    headline: e.to_string(),
                });
                self.pending_tape.take().map(GetDataAction::Downloaded)
            }
        }
    }

    /// Ask the provider which days it holds for the typed symbol.
    ///
    /// Refused while busy: [`Self::start`] clears the tape held for the day
    /// before, so a probe mid-chain would strand a day already on disk.
    pub fn probe(&mut self, out_dir: &str) {
        if self.symbol.trim().is_empty() || self.is_busy() {
            return;
        }
        self.available = None;
        self.days.selection.clear();
        self.start(
            self.request(None, 0, PathBuf::from(out_dir)),
            Phase::Probing,
        );
    }

    /// A request for the typed symbol, in the broker clock the trader stated.
    pub fn request(&self, day: Option<String>, context: u32, out_dir: PathBuf) -> DownloadRequest {
        DownloadRequest {
            symbol: self.symbol.trim().to_string(),
            day,
            context_sessions: context,
            out_dir,
            utc_offset_s: self.declared_clock,
        }
    }

    /// Start the download the three inputs describe; refused while
    /// [`Self::download_block`] names a reason.
    pub fn download(&mut self, out_dir: &str) {
        if self.download_block().is_some() {
            return;
        }
        if self.days.selection.len() > 1 {
            // Planned against the folder as it stands now, and asked with the
            // fields as they stand now, whatever they say later.
            self.phase = Phase::Idle;
            self.day_before_stage = None;
            let request = self.request(None, self.context_sessions, PathBuf::from(out_dir));
            self.days.begin(request.template());
            self.next_batch_day();
            return;
        }
        let Some(day) = self.days.selection.only().map(str::to_owned) else {
            return;
        };
        let request = self.request(Some(day), self.context_sessions, PathBuf::from(out_dir));
        self.start(request, Phase::Running { ticks: 0 });
    }

    pub fn start(&mut self, request: DownloadRequest, phase: Phase) {
        // Whatever the last request said about a day before is about that
        // request. Cleared here rather than at the button, so a probe cannot
        // leave the note from a download standing under it.
        self.day_before_stage = None;
        self.pending_tape = None;
        self.chain_day = None;
        self.days.forget_batch();
        self.request_out_dir = Some(request.out_dir.clone());
        self.phase = match self.launch(&request) {
            Ok(()) => phase,
            Err(e) => Phase::Failed {
                headline: e.to_string(),
                fix: Some(e.advice()),
            },
        };
    }

    /// Launch `request` and keep its job, logging every download the same way.
    pub fn launch(&mut self, request: &DownloadRequest) -> Result<(), DownloadError> {
        let job = replay_download::run(self.source.as_ref(), request)?;
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "REPLAY_DOWNLOAD_STARTED",
            source = self.source.label().as_str(),
            symbol = request.symbol.as_str(),
            day = if request.is_probe() {
                "(probe)"
            } else {
                request.day.as_deref().unwrap_or_default()
            },
            context_sessions = request.context_sessions,
            "downloading a replay session"
        );
        self.job = Some(job);
        Ok(())
    }

    /// Move whatever is running on, every frame, drawn or not — a queue of
    /// days must not stall behind a closed window — and say what landed.
    pub fn pump(&mut self, library: Option<&Library>, day_before: bool) -> Option<GetDataAction> {
        // Before the drain: a download finishing this frame has to read the
        // setting as it stands, not as it stood when the tick was last drawn.
        self.day_before = day_before;
        self.days.held.refresh(library, self.symbol.trim());
        self.day_before_target = self.resolve_day_before();
        self.poll()
    }

    /// The replay folder was scanned again: what it holds is read afresh.
    pub fn folder_rescanned(&mut self) {
        self.days.held.rescanned();
    }

    /// A *day before* tick made on this tab, for the browser that owns the
    /// setting. `None` when nothing was clicked.
    ///
    /// Drained separately from the drawn tab's action so a tick and a landed
    /// tape in one frame do not compete: only one action can be returned, the
    /// tape wins it, and a click that vanished with no trace would leave the
    /// box visibly flipping back next frame.
    pub fn take_day_before_change(&mut self) -> Option<bool> {
        self.day_before_change.take()
    }

    /// The sentence under the tick, from [`DownloadDays::day_before_note`]:
    /// split from the draw so a caption contradicting its box is a shape a
    /// test can look at.
    pub fn day_before_note(&self) -> String {
        let target = self.day_before_target.as_ref();
        self.days
            .day_before_note(self.day_before, self.available.is_some(), target)
    }

    /// Why Download cannot be pressed now, or `None` when it can: the first
    /// thing missing, in the order the tab is filled in.
    #[must_use]
    pub fn download_block(&self) -> Option<&'static str> {
        if self.symbol.trim().is_empty() {
            Some("Type a symbol first")
        } else if self.days.nothing_to_fetch() {
            Some("Every picked day is already here")
        } else if self.days.selection.is_empty() && self.available.is_none() {
            Some("Look up the symbol's days first")
        } else if self.days.selection.is_empty() {
            Some("Pick days from the calendar")
        } else if self.is_busy() {
            Some("Waiting for the terminal")
        } else {
            None
        }
    }

    /// The line above Download: what the picked days will cost, or `None`
    /// with nothing picked.
    ///
    /// Two tapes cost twice one tape, and nobody may find that out from a
    /// progress bar that keeps going after they expected it to stop. Both days
    /// are named, because "2 tapes from the 28th" is not what is downloaded.
    #[must_use]
    pub fn estimate_line(&self) -> Option<String> {
        if self.days.selection.len() > 1 {
            return Some(self.days.estimate(self.context_sessions));
        }
        let day = self.days.selection.only()?;
        let (days, tapes) = match self.day_before_to_fetch() {
            Some(earlier) => (format!("{day} + {earlier}"), 2),
            None => (day.to_owned(), 1),
        };
        Some(format!(
            "Tape {days} · about {} · run-up {} session(s) · under 1 MB",
            size_label(tape_bytes(tapes)),
            self.context_sessions
        ))
    }

    /// The *day before* tick, clicked on this tab.
    ///
    /// The mirror follows on the spot and the caption is resolved again, so
    /// neither draws the old state for a frame; the browser that owns the
    /// setting hears of it through [`Self::take_day_before_change`].
    pub fn set_day_before(&mut self, wanted: bool) {
        self.day_before = wanted;
        self.day_before_target = self.resolve_day_before();
        self.day_before_change = Some(wanted);
    }

    /// Stop whatever the terminal is doing: the job in flight and, in a
    /// several-day download, every day still waiting. Days already
    /// downloaded stay.
    pub fn cancel(&mut self) {
        self.days.cancel();
        if let Some(job) = self.job.as_ref() {
            job.cancel();
        }
    }
}

/// Why a session load ended without a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file could not be read; the reason and what to change.
    Unreadable {
        /// What went wrong, naming the file.
        message: String,
        /// What the trader can do about it.
        advice: String,
    },
    /// The worker went away before it answered.
    LoaderStopped,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable { message, advice } => write!(f, "{message}\n{advice}"),
            Self::LoaderStopped => f.write_str("the loader stopped before finishing"),
        }
    }
}

impl std::error::Error for LoadError {}

/// One recorded session being read off disk, away from the frame.
///
/// **Play session** starts it; the browser polls it every frame and takes the
/// parsed session once it has landed. A new start drops the load it replaces:
/// that worker finishes into a closed channel, so a stale session is never the
/// one opened.
#[derive(Default)]
pub struct SessionLoader {
    pending: Option<Receiver<Result<Session, SessionError>>>,
    loaded: Option<Session>,
}

impl SessionLoader {
    /// Read `path` on the `quantick-replay-load` thread, joining the session
    /// before it when `day_before` asks for it.
    pub fn start(&mut self, path: PathBuf, day_before: bool) {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("quantick-replay-load".into())
            .spawn(move || {
                let loaded = if day_before {
                    Session::load_with_day_before(&path, ParseOptions::default())
                } else {
                    Session::load(&path, ParseOptions::default())
                };
                let _ = sender.send(loaded);
            })
            .expect("spawn replay loader thread");
        self.wait_on(receiver);
    }

    /// Wait on a load started elsewhere, in place of any in flight.
    pub fn wait_on(&mut self, pending: Receiver<Result<Session, SessionError>>) {
        self.pending = Some(pending);
        self.loaded = None;
    }

    /// Whether a load is in flight.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    /// How the load in flight ended, once: `Ok` keeps the session for
    /// [`Self::take`], `Err` is the reason with its advice. `None` while it
    /// runs or when nothing was started.
    pub fn poll(&mut self) -> Option<Result<(), LoadError>> {
        let result = match self.pending.as_ref()?.try_recv() {
            Ok(Ok(session)) => {
                if let Some(problem) = session.day_before_problem.as_ref() {
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "REPLAY_DAY_BEFORE_UNUSABLE",
                        session = %session.label(),
                        detail = problem.detail.as_str(),
                        advice = problem.advice,
                        "the day before this session will not join it"
                    );
                }
                self.loaded = Some(session);
                Ok(())
            }
            Ok(Err(error)) => Err(LoadError::Unreadable {
                message: error.to_string(),
                advice: error.advice().to_owned(),
            }),
            Err(TryRecvError::Disconnected) => Err(LoadError::LoaderStopped),
            Err(TryRecvError::Empty) => return None,
        };
        self.pending = None;
        Some(result)
    }

    /// The loaded session, once; `None` before it lands or after it was taken.
    pub fn take(&mut self) -> Option<Session> {
        self.loaded.take()
    }
}

#[cfg(test)]
#[path = "replay_desk_tests.rs"]
mod replay_desk_tests;
