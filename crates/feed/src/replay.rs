//! Playing a recorded session back through the live-feed channel.
//!
//! Market replay is not a second chart mode: it is a *source*. The session's
//! trades are released on a playback clock and pushed down the very same
//! [`FeedEvent`] channel a live venue uses, so bar building, rendering,
//! navigation and metrics run the code path they always run and cannot drift
//! from live behaviour.
//!
//! Three things keep it smooth at 50×:
//!
//! - trades that fall due together travel as one [`FeedEvent::LiveBatch`], not
//!   one channel message each;
//! - the transport reads playback state from atomics, so drawing the bar costs
//!   no lock and cannot block the worker;
//! - a stalled UI (a dragged window, a slow frame) clamps the clock delta
//!   instead of releasing a minute of market in one jump.
//!
//! The clock itself lives in [`quantick_replay::clock`], is deterministic, and
//! never reads a wall clock — this module measures the time and tells it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

pub use quantick_replay::clock::ReplayControl;
use quantick_replay::clock::position_at_fraction;
use quantick_replay::format::civil_parts;
use quantick_replay::{PlaybackConfig, Playhead, Session};

use super::{FeedCommand, FeedEvent, FeedHandle};
use crate::config::FeedCapabilities;

/// How often the worker wakes while playing. Finer than a 60 fps frame, so the
/// chart never waits on the clock for a print that is already due.
const TICK_PLAYING: Duration = Duration::from_millis(8);

/// How often the worker wakes while paused — often enough to feel instant on
/// the next click, rare enough to be free.
const TICK_PAUSED: Duration = Duration::from_millis(33);

/// Largest real-time step one advance may take, whatever the wall clock says.
///
/// A frame that took 2 s (a dragged window, a stalled GPU) must not release 100
/// seconds of market at 50× in one lurch. The replay falls behind real time by
/// the overrun instead, which is visible and honest.
const MAX_DELTA_MS: f64 = 250.0;

/// Room for a few frames of batches, so a brief UI stall does not stall the
/// clock. Beyond that the worker blocks, which is the intended backpressure.
const EVENT_CHANNEL_CAPACITY: usize = 64;

/// How a session is opened.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayOptions {
    /// Speed to start at.
    pub speed: f32,
    /// Whether to start playing immediately.
    ///
    /// Off by default. A replay is a rehearsal, and it begins when the trader
    /// says so: a session that runs while they are still reading the chart
    /// costs them the open, and the only way back is a seek that rebuilds
    /// every bar. A scripted run that wants a moving tape asks for it outright.
    pub autoplay: bool,
    /// Market time that may pass with no prints before the clock skips ahead.
    pub skip_idle_over_ms: Option<i64>,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            speed: 1.0,
            autoplay: false,
            skip_idle_over_ms: Some(quantick_replay::clock::DEFAULT_SKIP_IDLE_MS),
        }
    }
}

/// Everything needed to start playing a session that is already loaded.
#[derive(Debug, Clone)]
pub struct ReplayRequest {
    /// The loaded session. Shared, so the UI can read its metadata without
    /// copying a few hundred thousand trades.
    pub session: Arc<Session>,
    /// How to open it.
    pub options: ReplayOptions,
}

/// Playback state, published by the worker and read by the UI every frame.
///
/// Atomics rather than a mutex: the transport bar reads six numbers per frame
/// and must never wait on the thread that is releasing trades.
#[derive(Debug)]
pub struct ReplayStatus {
    position_ms: AtomicI64,
    start_ms: AtomicI64,
    end_ms: AtomicI64,
    cursor: AtomicUsize,
    total: AtomicUsize,
    speed_bits: AtomicU32,
    playing: AtomicBool,
    finished: AtomicBool,
    /// How many restarts and seeks the worker applied, and where the last
    /// one landed: a reader that samples the position once per frame can
    /// tell a rerun that already advanced past its last sample from plain
    /// forward play, and knows where the rerun began.
    rewinds: AtomicU64,
    rewind_target_ms: AtomicI64,
}

impl ReplayStatus {
    fn new(playhead: &Playhead) -> Self {
        let status = Self {
            rewinds: AtomicU64::new(0),
            rewind_target_ms: AtomicI64::new(playhead.position_ms()),
            position_ms: AtomicI64::new(playhead.position_ms()),
            start_ms: AtomicI64::new(playhead.start_ms()),
            end_ms: AtomicI64::new(playhead.end_ms()),
            cursor: AtomicUsize::new(playhead.cursor()),
            total: AtomicUsize::new(playhead.total()),
            speed_bits: AtomicU32::new(playhead.speed().to_bits()),
            playing: AtomicBool::new(playhead.is_playing()),
            finished: AtomicBool::new(playhead.is_finished()),
        };
        status.publish(playhead);
        status
    }

    fn publish(&self, playhead: &Playhead) {
        self.position_ms
            .store(playhead.position_ms(), Ordering::Relaxed);
        self.cursor.store(playhead.cursor(), Ordering::Relaxed);
        self.speed_bits
            .store(playhead.speed().to_bits(), Ordering::Relaxed);
        self.playing.store(playhead.is_playing(), Ordering::Relaxed);
        self.finished
            .store(playhead.is_finished(), Ordering::Relaxed);
    }

    /// Market time reached, in epoch milliseconds.
    #[must_use]
    pub fn position_ms(&self) -> i64 {
        self.position_ms.load(Ordering::Relaxed)
    }

    /// Timestamp of the session's first print.
    #[must_use]
    pub fn start_ms(&self) -> i64 {
        self.start_ms.load(Ordering::Relaxed)
    }

    /// Timestamp of the session's last print.
    #[must_use]
    pub fn end_ms(&self) -> i64 {
        self.end_ms.load(Ordering::Relaxed)
    }

    /// How many prints have been released.
    #[must_use]
    pub fn played(&self) -> usize {
        self.cursor.load(Ordering::Relaxed)
    }

    /// How many prints the session holds.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    /// The current speed multiplier.
    #[must_use]
    pub fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }

    /// Whether playback is running.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// Whether the session has played out.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    /// Logical replay time: milliseconds of session time since the first
    /// trade, in the recording's own clock. This is the control trace's time
    /// axis (contract §11); wall-clock time never enters it.
    #[must_use]
    pub fn elapsed_ms(&self) -> i64 {
        self.position_ms().saturating_sub(self.start_ms())
    }

    /// Restarts and seeks applied so far; changes when the playhead jumped.
    #[must_use]
    pub fn rewinds(&self) -> u64 {
        self.rewinds.load(Ordering::Relaxed)
    }

    /// Where the last restart or seek landed, as session-elapsed
    /// milliseconds — the position the rerun started from.
    #[must_use]
    pub fn rewind_target_elapsed_ms(&self) -> i64 {
        self.rewind_target_ms
            .load(Ordering::Relaxed)
            .saturating_sub(self.start_ms())
    }

    /// The worker applied a restart or a seek that landed at `target_ms`.
    pub(crate) fn note_rewind(&self, target_ms: i64) {
        self.rewind_target_ms.store(target_ms, Ordering::Relaxed);
        self.rewinds.fetch_add(1, Ordering::Relaxed);
    }

    /// Move the published playhead, as a worker's forward play would.
    pub(crate) fn set_position_ms(&self, position_ms: i64) {
        self.position_ms.store(position_ms, Ordering::Relaxed);
    }

    /// How far through the session playback is, `0.0`..=`1.0`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        let (start, end) = (self.start_ms(), self.end_ms());
        let span = end.saturating_sub(start);
        if span <= 0 {
            return if self.is_finished() { 1.0 } else { 0.0 };
        }
        let elapsed = self.position_ms().saturating_sub(start) as f64;
        (elapsed / span as f64).clamp(0.0, 1.0) as f32
    }
}

/// The UI's window onto a playing session: what it is, and where it is.
#[derive(Debug, Clone)]
pub struct ReplayLink {
    /// The session being played, for its symbol, day and timezone.
    pub session: Arc<Session>,
    /// Live playback state.
    pub status: Arc<ReplayStatus>,
}

impl ReplayLink {
    /// Instrument and day, e.g. `WINJ26 · 2026-03-16`.
    #[must_use]
    pub fn label(&self) -> String {
        self.session.label()
    }

    /// `HH:MM:SS` on the clock the trader watched that day, the session's own
    /// timezone rather than this machine's: of the playhead, or of the fraction
    /// a held seek handle stands on, which is the time letting go lands on.
    #[must_use]
    pub fn clock_text(&self, held: Option<f32>) -> String {
        let status = &self.status;
        let position_ms = held.map_or(status.position_ms(), |fraction| {
            position_at_fraction(status.start_ms(), status.end_ms(), fraction)
        });
        let civil = civil_parts(position_ms, self.session.timezone());
        format!("{:02}:{:02}:{:02}", civil.hour, civil.minute, civil.second)
    }

    /// The instrument being replayed.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.session.symbol
    }

    /// Prints of the session's *own day* released so far, and how many it
    /// holds.
    ///
    /// The pair the transport bar draws and the control plane publishes, from
    /// one function because they are one answer. A day joined in front of the
    /// recording is context the chart was handed, not part of the session
    /// being rehearsed, so it is counted out of both — and a screen that says
    /// `0 / 1 446 989` beside a snapshot that says `1 504 020 / 2 951 009` is
    /// two surfaces disagreeing about the same session, which is a bug of its
    /// own class here rather than a rounding difference.
    #[must_use]
    pub fn day_prints(&self) -> (usize, usize) {
        let joined = self.session.day_before_prints();
        (
            self.status.played().saturating_sub(joined),
            self.status.total().saturating_sub(joined),
        )
    }

    /// Where the tape's clock stands: the playhead, and the time of the
    /// first print past the `applied` ones the chart holds.
    ///
    /// The chart's tape retains every print and never evicts a prefix. A
    /// replay reset replaces it before its new backfill, so `applied` is the
    /// cursor in this recording, a joined prior session included.
    #[must_use]
    pub fn clock_after(&self, applied: usize) -> (i64, Option<i64>) {
        let next_ms = self
            .session
            .trades
            .get(applied)
            .map(|trade| trade.timestamp_ms);
        (self.status.position_ms(), next_ms)
    }
}

impl ReplayLink {
    /// A link with no worker behind it: the status a fresh playhead over
    /// `session` publishes, and nothing releasing trades.
    ///
    /// For tests that need a tab to believe a recording is its source —
    /// `replay.is_some()` is the one flag the rest of the UI reads — without
    /// spawning playback and waiting on a thread.
    #[must_use]
    pub(crate) fn detached(session: Session) -> Self {
        let playhead = Playhead::new(&session.trades, PlaybackConfig::default());
        Self {
            status: Arc::new(ReplayStatus::new(&playhead)),
            session: Arc::new(session),
        }
    }
}

/// Start playing `request` on a background thread.
///
/// The returned handle carries the same channels a live feed does, plus a
/// [`ReplayLink`]. Dropping it stops the worker.
#[must_use]
pub fn spawn(request: ReplayRequest) -> FeedHandle {
    let (tx, rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
    // Replay streams no depth. The receiver exists so the UI drains one shape
    // of handle; it simply never yields an event.
    let (_book_tx, book_rx) = mpsc::channel(1);
    let (cmd_tx, cmd_rx) = mpsc::channel(16);

    let config = PlaybackConfig {
        speed: request.options.speed,
        skip_idle_over_ms: request.options.skip_idle_over_ms,
        ..PlaybackConfig::default()
    };
    // Opening past the day joined in front of the recording, when there is
    // one: those prints are context the chart is handed as history, not part
    // of the session being rehearsed. `day_before_prints` is 0 without a join,
    // which is exactly the playhead that was always built here.
    let mut playhead = Playhead::opening_at(
        &request.session.trades,
        config,
        request.session.day_before_prints(),
    );
    if request.options.autoplay {
        playhead.play();
    }
    let status = Arc::new(ReplayStatus::new(&playhead));
    let link = ReplayLink {
        session: Arc::clone(&request.session),
        status: Arc::clone(&status),
    };

    let session = Arc::clone(&request.session);
    std::thread::Builder::new()
        .name("quantick-replay".into())
        .spawn(move || play(session, playhead, status, tx, cmd_rx))
        .expect("spawn replay thread");

    FeedHandle {
        events: rx,
        book_events: book_rx,
        // A file on disk needs nothing started, and a session that failed to
        // parse never reaches this point: the browser that opened it reports.
        notices: super::silent_notices(),
        // A recording carries no depth and no venue to page trades from. It
        // does carry candles when a context file was downloaded beside it —
        // and only then. Synthesizing months of candles around a recorded hour
        // would present data the recording never held, so the capability
        // follows the file on disk rather than the fact that this is a replay.
        // The sizes in it are the sizes that were captured, so anything
        // measuring volume still works.
        capabilities: super::fixed_capabilities(FeedCapabilities {
            transport: false,
            book_capture: false,
            // A recording pages *candles*, never trades: the tape in the
            // file is the whole day, and there is no venue behind it to ask
            // for more prints. So this is flatly false, and the trade half of
            // the history control goes with it.
            //
            // It was once `context.is_some()` — a fact about a *candle* file
            // answering the *trade* capability — and the cost was the bug this
            // line is the fix for: a recording offered the "previous session"
            // reach, the trader pressed it, every request was answered with an
            // empty block, and the run gave up in silence. A capability is a
            // promise about what a request will return, and this source
            // returns no older print under any reach.
            history_paging: false,
            history_boundary: None,
            traded_volume: true,
            deal_counter: false,
            // The candles are the record it *can* page, and only when one was
            // downloaded beside it — which the chart marks as broker candles
            // wherever it draws them, so the trader reads what they got.
            ohlcv_history: request.session.context.is_some(),
            ohlcv_generation: 0,
            ohlcv_daily_generation: 0,
            ohlcv_aggressor_split: false,
            native_candle_intervals: false,
            order_routing: false,
        }),
        commands: cmd_tx,
        // A recording has no chain to attribute: its prints are as old as the
        // day they were captured, and the playback clock decides when they
        // appear. There is no delay here to blame anything for.
        latency: super::unsplit_latency(),
        replay: Some(link),
    }
}

/// Re-parse the context file only when it is not the one already in hand.
///
/// `seen` carries the modified time of the copy `context` was built from —
/// `None` before any read, which is also the state a session opened with a
/// context file already parsed is in, so the first request pays one parse and
/// no later one does unless the file really moved. A file the platform will
/// not stat is read: a missing timestamp is not evidence that nothing changed,
/// and the honest cost of not knowing is the parse.
///
/// Only replaced on success, like the reload it wraps: a download that
/// produced a malformed file must not blank out context already being read.
fn reload_changed_context(
    session: &Session,
    seen: &mut Option<std::time::SystemTime>,
) -> Option<quantick_replay::ContextSeries> {
    let stamp = std::fs::metadata(quantick_replay::context_path(&session.path))
        .and_then(|meta| meta.modified())
        .ok();
    if stamp.is_some() && stamp == *seen {
        return None;
    }
    let fresh = reload_context(session)?;
    *seen = stamp;
    Some(fresh)
}

/// The candles to answer one `FetchOhlcv` with, from the session's context.
///
/// The span is measured back from `until_ms`, and `until_ms` defaults to the
/// recording's first print rather than the wall clock: a session recorded in
/// March is being replayed today, and "the last week" has to mean a week of
/// *the market's* time or the whole context would fall outside it. A *load
/// older* passes the instant before the oldest candle already held, and gets
/// another span of the run-up in front of it — as far as the context file
/// reaches, which is the whole of a recording's past.
///
/// A recording with no context file answers empty and complete — that is the
/// whole truth about it, not a fetch that came up short.
///
/// Always one reply, whatever slicing the request asked for: the context is a
/// file already read into memory, so there is no venue round trip for slices
/// to hide behind, and cutting it up would buy the trader nothing but extra
/// rebuilds.
fn context_reply(
    context: Option<&quantick_replay::ContextSeries>,
    first_print_ms: i64,
    span_ms: i64,
    before_ms: Option<i64>,
) -> FeedEvent {
    let until_ms = before_ms.unwrap_or(first_print_ms);
    let Some(context) = context else {
        return FeedEvent::OhlcvHistory {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            bars: Vec::new(),
            slice: crate::OhlcvSlice::Last { complete: true },
        };
    };
    let earliest = until_ms.saturating_sub(span_ms);
    let bars: Vec<_> = context
        .bars
        .iter()
        .filter(|bar| bar.open_time >= earliest && bar.open_time <= until_ms)
        .cloned()
        .collect();
    // Short means "there is more market *before* the first bar returned" —
    // which is a claim about the old end of the window only. Counting against
    // the whole file answered that correctly while the filter had one bound;
    // with an upper bound it does not, because a context that also covers the
    // recording's own window (one downloaded after the session) has its
    // trailing bars cut by the filter, and reporting that as short would say
    // the run-up is missing when it is all there. So the count to beat is the
    // bars the file holds *at or before* this window's newest edge.
    let reachable = context
        .bars
        .iter()
        .filter(|bar| bar.open_time <= until_ms)
        .count();
    FeedEvent::OhlcvHistory {
        interval_ms: context.interval_ms,
        // Short for either of two reasons, and both are the same answer to the
        // caller: the download itself was clipped, or this span does not reach
        // the whole of what the file has before it.
        slice: crate::OhlcvSlice::Last {
            complete: context.complete && bars.len() == reachable,
        },
        bars,
    }
}

/// Re-read the context file beside a recording.
///
/// Returns `None` when there is none, or when the one on disk will not parse.
/// Either way the chart keeps whatever it was showing and the reason reaches
/// the log: a download that produced a malformed file must not blank out
/// context the trader was already reading.
fn reload_context(session: &Session) -> Option<quantick_replay::ContextSeries> {
    let path = quantick_replay::context_path(&session.path);
    let text = std::fs::read_to_string(&path).ok()?;
    match quantick_replay::parse_context(&text) {
        Ok(series) => {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_CONTEXT_RELOADED",
                file = %path.display(),
                candles = series.bars.len(),
                complete = series.complete,
                "picked up context from disk"
            );
            Some(series)
        }
        Err(e) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_CONTEXT_UNREADABLE",
                file = %path.display(),
                detail = %e,
                advice = e.advice(),
                "the context file beside this recording will not parse"
            );
            None
        }
    }
}

/// The playback loop. Returns as soon as the UI drops its end of either channel.
fn play(
    session: Arc<Session>,
    mut playhead: Playhead,
    status: Arc<ReplayStatus>,
    tx: mpsc::Sender<FeedEvent>,
    mut commands: mpsc::Receiver<FeedCommand>,
) {
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "REPLAY_STARTED",
        symbol = session.symbol.as_str(),
        session = %session.label(),
        file = %session.path.display(),
        trades = session.trades.len(),
        span_ms = session.span_ms(),
        speed = playhead.speed(),
        playing = playhead.is_playing(),
        day_before = session.day_before_label().unwrap_or_default().as_str(),
        day_before_prints = session.day_before_prints(),
        "replaying a recorded session"
    );

    // The chart opens on whatever the playhead has already passed: nothing at
    // all for a lone day, and the whole of a joined one in front of a session
    // that has the day before it. Either way the backfill resolves the UI's
    // initial "loading history" state right away.
    let opening = session.trades[..playhead.cursor()].to_vec();
    if tx.blocking_send(FeedEvent::Backfilled(opening)).is_err() {
        return;
    }

    let trades = &session.trades[..];
    // Held apart from the session so "load older" can replace it without
    // touching the playhead or the trades being released.
    let mut context = session.context.clone();
    // When the context file this copy came from was last written, so a request
    // that finds it unchanged skips the parse. `None` until the first request
    // asks — see `reload_changed_context`.
    let mut context_seen: Option<std::time::SystemTime> = None;
    let mut last = Instant::now();
    let mut reported_finished = false;

    let mut drained = Vec::new();
    loop {
        // 1. Controls first, so a click is honoured before the next batch.
        drained.clear();
        loop {
            match commands.try_recv() {
                Ok(FeedCommand::Replay(control)) => drained.push(control),
                // Answered from the context file beside the recording, or
                // answered empty — but always answered exactly once, or the
                // pane waits for a reply that never comes.
                Ok(FeedCommand::FetchOhlcv {
                    span_ms, before_ms, ..
                }) => {
                    // Pick up a context file that has *changed* since it was
                    // parsed — the trader downloads more of the run-up from
                    // inside the replay, and the copy taken when the session
                    // opened predates it. Re-read rather than reopened, so the
                    // playhead never moves: asking for more history mid-replay
                    // must not cost the trader their place.
                    //
                    // Gated on the file's own timestamp, not done every time.
                    // A quarter of 1-minute candles is well over a hundred
                    // thousand rows, and this runs on the playback thread,
                    // whose next step measures the wall time that passed — so
                    // an unconditional parse on the *opening* request would be
                    // charged to the playhead and released as a burst of
                    // market. A `metadata` call is not.
                    //
                    // This lived on `LoadOlder` until the capability above
                    // stopped claiming a recording could page trades. It is
                    // the same act, now on the request that actually answers
                    // with candles.
                    if let Some(fresh) = reload_changed_context(&session, &mut context_seen) {
                        context = Some(fresh);
                    }
                    let reply =
                        context_reply(context.as_ref(), session.start_ms(), span_ms, before_ms);
                    if tx.blocking_send(reply).is_err() {
                        return; // UI gone
                    }
                }
                // "Load older" on a recording cannot page a venue — there is
                // none — and since `history_paging` says so the UI no longer
                // offers the gesture. Still answered, and answered empty: a
                // request queued before a source switch, or sent by an
                // operator through the `QUANTICK_LOAD_OLDER` hook, has raised
                // a wait that only a reply can lower, and a spinner left
                // turning over a record that will never grow is the same lie
                // in a smaller place. The run-up lives on `FetchOhlcv` above.
                Ok(FeedCommand::LoadOlder { .. }) => {
                    if tx
                        .blocking_send(FeedEvent::HistoryPrepended(Vec::new()))
                        .is_err()
                    {
                        return; // UI gone
                    }
                }
                // Other live-feed commands have no meaning for a recording, and
                // none of them is something the UI waits on. Ignored rather
                // than refused: the UI gates them by capability, and a stray
                // one must not kill playback.
                Ok(_) => {}
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => return,
            }
        }
        if !drained.is_empty() {
            let (immediate, position) = coalesce(&drained);
            // `Playhead::play` on a finished session parks the cursor back on
            // the open, so pressing play at the end *is* a restart — and every
            // restart is a position change. `coalesce` is pure and cannot ask
            // the playhead whether it is finished, so it is recognised here,
            // before the controls are applied and the answer changes. Without
            // it the session is released a second time onto a chart that
            // already holds it — every bar of the day drawn twice — and a
            // control-trace walk never sees that the playhead moved back.
            let play_restarts = playhead.is_finished()
                && immediate.iter().any(|control| {
                    matches!(control, ReplayControl::Play | ReplayControl::TogglePlay)
                });
            for control in immediate {
                if !apply(control, &mut playhead, trades, &tx, &session) {
                    return; // UI gone
                }
            }
            // Unless an explicit seek or restart came in the same batch: that
            // one rebuilds below, from the position that actually wins.
            if play_restarts && position.is_none() {
                if !rebuild_from_cursor(&playhead, trades, &tx, &session, "play_at_end") {
                    return; // UI gone
                }
                status.publish(&playhead);
                status.note_rewind(playhead.position_ms());
            }
            if let Some(control) = position {
                if !apply(control, &mut playhead, trades, &tx, &session) {
                    return;
                }
                // The new position first, the rewind count after it. A reader
                // that samples between the two must never see the count move
                // while the position is still the pre-seek one: it would
                // rewind its walk and then replay everything up to where the
                // playhead *used* to be, all in one frame. This order can
                // only be seen the other way round, which the reader's own
                // "the position went backwards" check already handles.
                status.publish(&playhead);
                status.note_rewind(playhead.position_ms());
            }
            reported_finished = false;
            last = Instant::now();
        }

        // 2. Release whatever the clock says is due.
        let now = Instant::now();
        let delta = (now.saturating_duration_since(last).as_secs_f64() * 1000.0).min(MAX_DELTA_MS);
        last = now;

        let batch = playhead.advance(trades, delta);
        if !batch.is_empty() {
            let due = trades[batch.range()].to_vec();
            if tx.blocking_send(FeedEvent::LiveBatch(due)).is_err() {
                return;
            }
        }
        status.publish(&playhead);

        if playhead.is_finished() && !reported_finished {
            reported_finished = true;
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_FINISHED",
                symbol = session.symbol.as_str(),
                session = %session.label(),
                trades = playhead.total(),
                action = "await_transport_command",
                "recorded session played out"
            );
        }

        std::thread::sleep(if playhead.is_playing() && !playhead.is_finished() {
            TICK_PLAYING
        } else {
            TICK_PAUSED
        });
    }
}

/// Split a drained batch of controls into the ones applied in order and the one
/// position command that survives.
///
/// Moving the playhead rebuilds the chart from the session's history — work
/// proportional to the whole recording — so applying every queued seek would
/// throw away all but the last rebuild. Only the newest position command
/// (`Restart` or `SeekToFraction`) is kept, and it is applied after the others
/// so the last thing asked for is where playback lands. Play, pause and speed
/// are cheap and orthogonal, so they keep their order.
fn coalesce(controls: &[ReplayControl]) -> (Vec<ReplayControl>, Option<ReplayControl>) {
    let mut immediate = Vec::new();
    let mut position = None;
    for control in controls {
        match control {
            ReplayControl::Restart | ReplayControl::SeekToFraction(_) => position = Some(*control),
            other => immediate.push(*other),
        }
    }
    (immediate, position)
}

/// Apply one transport command. Returns `false` when the UI has gone away.
fn apply(
    control: ReplayControl,
    playhead: &mut Playhead,
    trades: &[quantick_engine::Trade],
    tx: &mpsc::Sender<FeedEvent>,
    session: &Session,
) -> bool {
    match control {
        ReplayControl::Play => playhead.play(),
        ReplayControl::Pause => playhead.pause(),
        ReplayControl::TogglePlay => playhead.toggle(),
        ReplayControl::SetSpeed(speed) => {
            playhead.set_speed(speed);
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_SPEED_CHANGED",
                symbol = session.symbol.as_str(),
                speed = playhead.speed(),
                "replay speed changed"
            );
        }
        ReplayControl::Restart => {
            playhead.restart();
            return rebuild_from_cursor(playhead, trades, tx, session, "restart");
        }
        ReplayControl::SeekToFraction(fraction) => {
            playhead.seek_to_fraction(trades, fraction);
            return rebuild_from_cursor(playhead, trades, tx, session, "seek");
        }
    }
    true
}

/// Rebuild the chart so it matches the playhead exactly.
///
/// Seeking either direction resends the whole session up to the new position as
/// history. Bars already closed cannot be reopened, and a forward-only patch
/// would leave the chart showing a series the position no longer explains — so
/// both directions take the same honest path.
fn rebuild_from_cursor(
    playhead: &Playhead,
    trades: &[quantick_engine::Trade],
    tx: &mpsc::Sender<FeedEvent>,
    session: &Session,
    reason: &'static str,
) -> bool {
    let cursor = playhead.cursor();
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "REPLAY_SEEK",
        symbol = session.symbol.as_str(),
        reason,
        position_ms = playhead.position_ms(),
        played = cursor,
        total = playhead.total(),
        action = "rebuild_chart_from_history",
        "replay position moved"
    );
    if tx.blocking_send(FeedEvent::Reset).is_err() {
        return false;
    }
    tx.blocking_send(FeedEvent::Backfilled(trades[..cursor].to_vec()))
        .is_ok()
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod replay_tests;

/// Test support, published on purpose.
///
/// The tests that need to drive a replay's published state live in
/// `quantick-ui-egui`, which owns the tab the state is published to — so
/// `#[cfg(test)]` cannot serve them: the attribute is false when this crate is
/// compiled as a dependency, and the items would vanish exactly where they are
/// wanted. This repo's answer to that is a module declared as test support and
/// documented as part of what the crate is, the way `engine::fixture` is,
/// rather than a cargo feature.
///
/// Everything here reaches a `pub(crate)` item, so the module boundary is the
/// only door: a production caller cannot move a playhead by accident, because
/// nothing outside this module can name the setter at all.
pub mod test_support {
    use quantick_replay::Session;

    use super::{ReplayLink, ReplayStatus};

    /// A [`ReplayLink`] with no worker behind it: the status a fresh playhead
    /// over `session` publishes, and nothing releasing trades.
    ///
    /// For a test that needs a tab to believe a recording is its source —
    /// `replay.is_some()` is the one flag the rest of the UI reads — without
    /// spawning playback and waiting on a thread.
    #[must_use]
    pub fn detached_link(session: Session) -> ReplayLink {
        ReplayLink::detached(session)
    }

    /// Move the published playhead, as a worker's forward play would.
    pub fn set_position_ms(status: &ReplayStatus, position_ms: i64) {
        status.set_position_ms(position_ms);
    }

    /// Note a restart or a seek that landed at `target_ms`, as the worker does.
    pub fn note_rewind(status: &ReplayStatus, target_ms: i64) {
        status.note_rewind(target_ms);
    }
}
