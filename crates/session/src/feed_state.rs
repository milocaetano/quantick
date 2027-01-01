//! A tab's feed state: what the transport last said, the readings taken off
//! the tape, and the recording it plays, if any.
//!
//! Contract: plain state. It pulls only through a [`LinkPort`] it is lent;
//! what changes while nothing is pulled (capabilities, latency split, replay
//! playhead) is told to it as a [`FeedReading`] once a tick and on every
//! attach. The wall clock and the harness hooks ([`FeedHooks`]) are handed
//! in, so every judgement here stays deterministic.

use std::path::Path;
use std::sync::Arc;

use quantick_engine::civil::{CivilDate, ClockPrecision, TzOffset, fmt_clock};
use quantick_paper::report::replay_day::DayResult;
use quantick_replay::Session;
use quantick_replay::clock::{Playback, position_at_fraction};
use quantick_replay::format::FileHeader;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::day_reference::VenueQuote;
use quantick_sources::drain_time::DrainTime;
use quantick_sources::feed_event::{FeedConnectionState, FeedEvent, FeedIntegrity, FeedNotice};
use quantick_sources::link_port::{LinkPort, Pull};
use quantick_sources::notice_report::{NoticeAction, RollNote};
use quantick_sources::recovery::{AutoRoll, Stall};
use quantick_sources::seams::TimelineSeams;
use quantick_sources::stall::{self, ForcedStall, StallInput};
use quantick_sources::sync::{
    self as feed_sync, Desync, LinkState, SyncInput, SyncLimits, SyncWatch,
};
use quantick_sources::timing::FeedLatency;

use crate::feed_retry::{Retry, Step};

/// The attention a session whose event channel closed reports.
pub const FEED_ENDED_HEADLINE: &str = "the feed ended - no more prints will arrive";
/// What the trader does about it: a new session.
pub const FEED_ENDED_NEXT_STEP: &str = "Reconnect to start a new feed session.";
/// Said while quantick waits to reconnect a plugin that stopped.
pub const PLUGIN_RETRY_HEADLINE: &str = "the plugin stopped; reconnecting";
/// Said once quantick stops reconnecting a plugin that keeps stopping.
pub const PLUGIN_GAVE_UP_HEADLINE: &str = "the plugin keeps stopping; no more automatic tries";

/// Why a tab shows another contract than it was opened on: it rolled off one
/// the venue no longer lists onto the one its feed config names next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rolled {
    pub from: String,
    pub to: String,
}

impl Rolled {
    /// What the trader reads beside the status word.
    #[must_use]
    pub fn sentence(&self) -> String {
        quantick_sources::recovery::rolled_sentence(&self.from, &self.to)
    }
}

/// The order book's side of the link: which capture generation the tab
/// asked for last, and whether a closed book channel was already reported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BookLink {
    pub capture_epoch: u64,
    pub channel_closed_reported: bool,
    /// The attached feed session was asked for the book. A new session (a
    /// reconnect) starts without one, whatever the tape is still recording.
    pub session_asked: bool,
}

/// What the feed host reads off its running feed and tells the tab.
#[derive(Debug, Clone, Copy)]
pub struct FeedReading {
    /// What the running feed can really do, narrowed once a session knows
    /// what the symbol offers.
    pub capabilities: FeedCapabilities,
    /// Where this feed's delay is being spent; `None` on a provider that
    /// cannot cut its own chain, and until the first sample arrives.
    pub latency: Option<FeedLatency>,
    /// The playhead of the recording the feed plays, if it plays one.
    pub playback: Option<Playback>,
}

/// The harness hooks a feed state opens with, read by the host and handed in.
/// A live session leaves every one unset.
#[derive(Debug, Clone, Copy, Default)]
pub struct FeedHooks {
    /// A stall forced by `QUANTICK_FEED_STALL`.
    pub forced_stall: Option<ForcedStall>,
    /// The demo gap the timeline lands, in milliseconds.
    pub demo_gap_ms: Option<i64>,
    /// A latency split forced by `QUANTICK_FAKE_LATENCY_SPLIT`.
    pub forced_latency: Option<FeedLatency>,
}

/// The recording a tab plays, and where its playhead was told to stand.
#[derive(Debug, Clone)]
pub struct ReplayView {
    /// The session being played, for its symbol, day and timezone.
    pub session: Arc<Session>,
    /// The playhead, as last told.
    pub status: Playback,
    /// How the day went, once its last print is out.
    pub result: Option<DayResult>,
}

impl ReplayView {
    /// How the day went on one line: the strip's words and `session.replay`'s.
    #[must_use]
    pub fn result_line(&self) -> Option<String> {
        let gaps = self.session.header.gaps.as_ref();
        let holes = quantick_replay::session::holes_note(gaps.map(Vec::len));
        (self.result.as_ref()).map(|result| result.line(holes.as_deref()))
    }

    /// The day this recording is of, as the replay's lock counts it.
    #[must_use]
    pub fn recorded_day(&self) -> (i64, Option<CivilDate>) {
        let named = self.session.date.map(|date| {
            let (month, day) = (i64::from(date.month), i64::from(date.day));
            CivilDate::from_ymd(i64::from(date.year), month, day)
        });
        (self.session.day_start_ms(), named)
    }

    /// Where the recording says its trade sides come from.
    #[must_use]
    pub fn side_source(&self) -> &str {
        let source = self.session.header.side_source.as_deref();
        source.unwrap_or("not recorded")
    }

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
        let position_ms = held.map_or(status.position_ms, |fraction| {
            position_at_fraction(status.start_ms, status.end_ms, fraction)
        });
        let tz = TzOffset::new(self.session.timezone().minutes());
        fmt_clock(position_ms, tz, ClockPrecision::Second)
    }

    /// The instrument being replayed.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.session.symbol
    }

    /// Prints of the session's *own day* released so far, and how many it
    /// holds: the one answer the transport bar and the control plane both
    /// read, so they cannot disagree. A day joined in front of the recording
    /// is context, not the session being rehearsed, and is counted out.
    #[must_use]
    pub fn day_prints(&self) -> (usize, usize) {
        let joined = self.session.day_before_prints();
        (
            self.status.played.saturating_sub(joined),
            self.status.total.saturating_sub(joined),
        )
    }

    /// The playhead, and the time of the first print past the `applied` ones
    /// the chart holds. `applied` is the cursor in this recording, a joined
    /// prior session included: the chart's tape never evicts a prefix.
    #[must_use]
    pub fn clock_after(&self, applied: usize) -> (i64, Option<i64>) {
        let next_ms = self
            .session
            .trades
            .get(applied)
            .map(|trade| trade.timestamp_ms);
        (self.status.position_ms, next_ms)
    }
}

/// The feed half of a tab: notices, transport state, told readings and the
/// newest live trade.
pub struct FeedState {
    /// The newest notice, held until the feed says it is over: a feed that
    /// blocks once and goes quiet must keep saying so.
    pub notice: FeedNotice,
    /// The roll the attach that started this session explains, beside
    /// whatever [`Self::notice`] says. Only the next attach replaces it;
    /// nothing the feed says does, because the roll that led here stays true.
    pub rolled: Option<Rolled>,
    /// Whether this tab, opened from a saved workspace, rolls itself off a
    /// contract [`Self::notice`] says the venue no longer lists, and the roll
    /// on offer. Kept across attaches: the roll it makes is one.
    pub auto_roll: AutoRoll,
    /// Wall clock when the running feed session was attached — the floor for
    /// judging a first connection that never lands.
    pub feed_attached_ms: i64,
    /// Wall clock when [`Self::feed_connection`] last changed: the reconnect
    /// budget's anchor. Never the notice, which a supervisor alternating
    /// `Lost` and `Waiting` re-stamps forever while the transport stays broken.
    pub connection_since_ms: i64,
    /// Feed sessions taken over since it opened. `feed.status` reports it so a
    /// client that lost a `feed.reconnect` or `feed.reload` answer can tell
    /// whether the tab really took a new session.
    feed_generation: u64,
    /// A stall forced by `QUANTICK_FEED_STALL` for a scripted run; overrides
    /// the judgement, and is `None` in a live session.
    pub forced_stall: Option<ForcedStall>,
    /// The resume floor after a reconnect that kept the timeline, and the
    /// silences no print covers; a reload clears them with the diagnostics.
    pub seams: TimelineSeams,
    /// Cumulative source-message integrity; gaps alone are a bounded view.
    pub feed_integrity: FeedIntegrity,
    /// State last reported by the live trade transport, independent from how
    /// often that market prints and from the last observed arrival latency.
    /// It outlives the feed: a reader that says it uses [`Self::connected`]
    /// or [`Self::connection_word`].
    pub feed_connection: FeedConnectionState,
    /// What the running feed can really do, as last told.
    pub feed_capabilities: FeedCapabilities,
    /// Where this feed's delay is being spent, as last told: the newest
    /// sample, never a queue.
    pub feed_latency: Option<FeedLatency>,
    /// A latency split forced by `QUANTICK_FAKE_LATENCY_SPLIT` for a scripted
    /// run; overrides the feed's own, and is `None` in a live session.
    pub forced_latency: Option<FeedLatency>,
    /// `Some` exactly while a recording is this tab's source: the one replay
    /// flag the rest of the UI checks. Per tab; the others keep streaming.
    pub replay: Option<ReplayView>,
    pub book: BookLink,
    /// Exchange-to-UI delay measured when the newest live trade arrived.
    /// Stable while the tape is quiet: market inactivity is not transport lag.
    pub latest_trade_latency_ms: Option<i64>,
    /// Timestamp of the newest live trade (epoch ms): what the tape age
    /// compares wall clock against, unlike the latency frozen at arrival.
    pub latest_trade_ms: Option<i64>,
    /// What the venue said of this session's price
    /// ([`FeedEvent::DayReference`], [`FeedEvent::PriceDecimals`]) and its
    /// live prints' decimals; reset by an attach, which may change the market.
    pub quote: VenueQuote,
    pub live_trades: u64,
    /// From drain start to drain end, per live print, never a recording's;
    /// reset by [`Self::attach`], so a new feed session starts its own window.
    pub drain_time: DrainTime,
    /// The drain-start stamp of each live print the running drain carried,
    /// recorded into [`Self::drain_time`] when the drain ends.
    drain_prints: Vec<i64>,
    /// A session of this link has connected at least once.
    connected_once: bool,
    /// The running session's event channel closed and the end was reported.
    ended_reported: bool,
    /// Whether an ended plugin session is reconnected without a hand.
    retry: Retry,
    /// When new entries paused on this link, kept across attaches.
    sync_watch: SyncWatch,
    /// Wall clock when the newest live print or book event of this session
    /// arrived here: the entry pause ages the tape from it, never from a
    /// venue stamp a clock offset would skew.
    latest_arrival_ms: Option<i64>,
}

impl FeedState {
    /// The state of a freshly spawned feed playing `recording`, if any,
    /// attached at `now_ms` and told `reading`.
    #[must_use]
    pub fn new(
        recording: Option<Arc<Session>>,
        reading: FeedReading,
        hooks: FeedHooks,
        now_ms: i64,
    ) -> Self {
        let mut state = Self {
            notice: FeedNotice::Clear,
            rolled: None,
            feed_attached_ms: now_ms,
            connection_since_ms: now_ms,
            feed_generation: 0,
            forced_stall: hooks.forced_stall,
            seams: TimelineSeams::with_demo(hooks.demo_gap_ms),
            feed_integrity: FeedIntegrity::default(),
            feed_connection: FeedConnectionState::Connecting,
            feed_capabilities: reading.capabilities,
            feed_latency: None,
            forced_latency: hooks.forced_latency,
            replay: None,
            book: BookLink::default(),
            latest_trade_latency_ms: None,
            latest_trade_ms: None,
            quote: VenueQuote::default(),
            live_trades: 0,
            drain_time: DrainTime::default(),
            drain_prints: Vec::new(),
            auto_roll: AutoRoll::default(),
            connected_once: false,
            ended_reported: false,
            retry: Retry::default(),
            sync_watch: SyncWatch::default(),
            latest_arrival_ms: None,
        };
        state.play(recording, reading);
        state
    }

    /// Take over a freshly spawned feed playing `recording`, if any, at
    /// `now_ms`, told `reading`. The notice and transport state start clean:
    /// the old feed's trouble is not the new one's. Only a roll leaves an
    /// explanation, in [`Self::rolled`].
    pub fn attach(&mut self, recording: Option<Arc<Session>>, reading: FeedReading, now_ms: i64) {
        self.feed_generation = self.feed_generation.saturating_add(1);
        self.notice = FeedNotice::Clear;
        self.rolled = self
            .auto_roll
            .take_rolled()
            .map(|(from, to)| Rolled { from, to });
        self.feed_attached_ms = now_ms;
        self.connection_since_ms = self.feed_attached_ms;
        self.feed_connection = FeedConnectionState::Connecting;
        self.book.channel_closed_reported = false;
        self.book.session_asked = false;
        self.ended_reported = false;
        self.retry.attach(self.live_trades);
        self.drain_time.clear();
        self.drain_prints.clear();
        self.latest_arrival_ms = None;
        self.quote = VenueQuote::default();
        self.play(recording, reading);
    }

    fn play(&mut self, recording: Option<Arc<Session>>, reading: FeedReading) {
        self.replay = recording.map(|session| ReplayView {
            session,
            status: reading.playback.unwrap_or_default(),
            result: None,
        });
        self.tell(reading);
    }

    /// The host's readings of the running feed, told once a tick. A playhead
    /// moves the recording's; a feed that plays nothing leaves it alone.
    pub fn tell(&mut self, reading: FeedReading) {
        self.feed_capabilities = reading.capabilities;
        self.feed_latency = reading.latency;
        if let (Some(replay), Some(playback)) = (self.replay.as_mut(), reading.playback) {
            replay.status = playback;
        }
    }

    /// Forget the gaps, integrity count and resume floor of a timeline a
    /// market switch or a reload threw away.
    pub fn forget_timeline(&mut self) {
        self.seams.forget();
        self.retry.forget();
        self.feed_integrity = FeedIntegrity::default();
    }

    /// How many feed sessions this state has taken over since it opened.
    #[must_use]
    pub fn feed_generation(&self) -> u64 {
        self.feed_generation
    }

    /// Drain `port`'s notices as of `now_ms`, keeping only the newest: a burst
    /// must not queue cards to show one by one. A contract the venue does not
    /// list stays named through the retries until a session connects or
    /// another attention replaces it.
    pub fn drain_notices_at(&mut self, port: &mut impl LinkPort, now_ms: i64) {
        while let Some(notice) = port.next_notice() {
            // Queued before the session ended, these describe a session that
            // is gone; only the provider's own attention outranks the end.
            if self.ended_reported && !matches!(notice, FeedNotice::Attention { .. }) {
                continue;
            }
            let held = matches!(
                self.notice,
                FeedNotice::Attention {
                    unlisted: Some(_),
                    ..
                }
            );
            let next = match notice {
                FeedNotice::Connected => {
                    // A contract that streams is listed: rolls wait for a hand.
                    self.auto_roll.disarm();
                    self.retry.said(false);
                    self.set_connection(FeedConnectionState::Connected, now_ms);
                    FeedNotice::Clear
                }
                FeedNotice::Reconnecting { .. } => {
                    self.set_connection(FeedConnectionState::Reconnecting, now_ms);
                    if held {
                        continue;
                    }
                    notice
                }
                FeedNotice::Working { .. } | FeedNotice::Clear if held => continue,
                FeedNotice::Clear | FeedNotice::Working { .. } | FeedNotice::Attention { .. } => {
                    notice
                }
            };
            if matches!(next, FeedNotice::Attention { .. }) {
                self.retry.said(true);
            }
            self.notice = next;
        }
    }

    /// The running session's next event from `port`, or `None` once nothing
    /// is waiting. A closed channel is a feed that is gone, a fact rather than
    /// a stall's inference: reported once per session as an attention, unless
    /// the provider already raised one, and logged under `symbol`.
    pub fn next_event(&mut self, port: &mut impl LinkPort, symbol: &str) -> Option<FeedEvent> {
        match port.next_event() {
            Pull::Item(event) => Some(event),
            Pull::Empty => None,
            Pull::Closed => {
                if !self.ended_reported {
                    self.ended_reported = true;
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "FEED_EVENT_CHANNEL_CLOSED",
                        symbol,
                        action = "retain_chart_and_wait_for_reconnect",
                        "feed event channel closed"
                    );
                    if !matches!(self.notice, FeedNotice::Attention { .. }) {
                        self.notice =
                            FeedNotice::attention(FEED_ENDED_HEADLINE, FEED_ENDED_NEXT_STEP);
                    }
                }
                None
            }
        }
    }

    /// Whether to press Reconnect now for a data plugin's ended session, as
    /// of `now_ms`: after a wait the chart says it is reconnecting through.
    pub(crate) fn plugin_reconnect_due(&mut self, now_ms: i64) -> bool {
        if !self.ended() {
            return false;
        }
        let lived_ms = now_ms.saturating_sub(self.feed_attached_ms);
        match self.retry.step(now_ms, self.live_trades, lived_ms) {
            Step::Nothing => {}
            Step::Scheduled => {
                let headline = PLUGIN_RETRY_HEADLINE.to_owned();
                self.notice = FeedNotice::Reconnecting { headline };
                self.set_connection(FeedConnectionState::Reconnecting, now_ms);
            }
            Step::GaveUp => {
                let headline = PLUGIN_GAVE_UP_HEADLINE;
                self.notice = FeedNotice::attention(headline, FEED_ENDED_NEXT_STEP);
            }
            Step::Press => return true,
        }
        false
    }

    /// A saved workspace opened this tab on `symbol`: it may roll itself off
    /// it — unless its feed has already connected or streamed here, which
    /// proves the contract listed, as when an import adopts a live tab.
    pub fn arm_auto_roll(&mut self, symbol: &str) {
        let streamed = self.connected_once
            || self.feed_connection == FeedConnectionState::Connected
            || self.live_trades > 0;
        if !streamed {
            self.auto_roll.arm(symbol);
        }
    }

    /// The roll off the unlisted contract the notice names, as the last settle
    /// found it: the configured next contract, or why it cannot roll now.
    /// Every surface that offers the roll, and the control plane, read this.
    #[must_use]
    pub fn roll_offer(&self) -> Option<Result<&str, &'static str>> {
        let FeedNotice::Attention {
            unlisted: Some(from),
            ..
        } = &self.notice
        else {
            return None;
        };
        let offer = self.auto_roll.offer().filter(|offer| &offer.from == from)?;
        Some(offer.to.as_deref().map_err(|reason| *reason))
    }

    /// [`Self::roll_offer`] as a report carries it.
    #[must_use]
    pub fn roll_note(&self) -> Option<RollNote<'_>> {
        self.roll_offer().map(RollNote::from)
    }

    /// The one-click control beside the word and on the empty chart: the roll
    /// on offer, else Reconnect — what the popup offers first.
    #[must_use]
    pub fn quick_action(&self) -> NoticeAction {
        match self.roll_offer() {
            Some(Ok(to)) => NoticeAction::Roll(to.to_owned()),
            _ => NoticeAction::Reconnect,
        }
    }

    /// Move the transport to `state`. Only a real transition stamps: a
    /// repeated state must not reset the budget measured from it.
    pub fn set_connection(&mut self, state: FeedConnectionState, now_ms: i64) {
        if self.feed_connection != state {
            self.feed_connection = state;
            self.connection_since_ms = now_ms;
        }
        self.connected_once |= state == FeedConnectionState::Connected;
    }

    /// Whether the live session is gone. A recording has no connection to end.
    fn ended(&self) -> bool {
        self.ended_reported && self.replay.is_none()
    }

    /// Whether the transport is up on a feed that has not ended.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.feed_connection == FeedConnectionState::Connected && !self.ended()
    }

    /// The transport's state in one wire word; `ended` once the feed is gone.
    #[must_use]
    pub fn connection_word(&self) -> &'static str {
        if self.ended() {
            "ended"
        } else {
            self.feed_connection.word()
        }
    }

    /// This tab's judgement about a feed that has stopped delivering, or
    /// `None` while it is merely slow, as [`quantick_sources::stall`] decides
    /// it. The caller supplies wall clock and the tape's age; `transport` says
    /// whether the source has a transport to recover at all.
    #[must_use]
    pub fn stall_at(
        &self,
        recovery_hint: &str,
        provider_name: &str,
        transport: bool,
        tape_age_ms: Option<i64>,
        now_ms: i64,
    ) -> Option<Stall> {
        if let Some(forced) = self.forced_stall {
            return Some(forced.stall(recovery_hint, provider_name));
        }
        stall::assess(
            &StallInput {
                notice: &self.notice,
                connection_since_ms: self.connection_since_ms,
                connection: self.feed_connection,
                tape_age_ms,
                attached_ms: self.feed_attached_ms,
                recovery_hint,
                provider_name,
                replaying: self.replay.is_some() || !transport,
            },
            now_ms,
        )
    }

    /// Whether new entries pause on this tab as of `now_ms`, as
    /// [`quantick_sources::sync`] judges this state's readings; logs each edge
    /// under `symbol`. `offline` is the chart's latched stall. The transport
    /// is up only once the feed says it connected.
    pub fn sync_at(
        &mut self,
        symbol: &str,
        offline: bool,
        limits: SyncLimits,
        now_ms: i64,
    ) -> Option<Desync> {
        let link = match self.feed_connection {
            _ if offline => LinkState::Offline,
            FeedConnectionState::Connected => LinkState::Up,
            FeedConnectionState::Connecting | FeedConnectionState::Reconnecting => {
                LinkState::Attempting
            }
        };
        let desync = feed_sync::assess(&SyncInput {
            replaying: self.replay.is_some() || !self.feed_capabilities.transport,
            link,
            link_for_ms: now_ms.saturating_sub(self.connection_since_ms),
            latency: self.latency_split(),
            // Before the session's first arrival, silence counts from when
            // the transport last changed state: a feed that connects and
            // never streams pauses, as one that stops streaming does.
            tape_age_ms: Some(
                now_ms
                    .saturating_sub(self.latest_arrival_ms.unwrap_or(self.connection_since_ms))
                    .max(0),
            ),
            notice: &self.notice,
            limits,
        });
        let first_connect = !self.connected_once && link == LinkState::Attempting;
        if let Some(change) = self
            .sync_watch
            .step(desync.is_some(), first_connect, now_ms)
        {
            let drain_time = self.drain_time.summary();
            feed_sync::log_change(change, desync.as_ref(), symbol, drain_time);
        }
        desync
    }

    /// A book event drained at `received_at_ms`: the tape is still arriving.
    pub fn observe_book_arrival(&mut self, received_at_ms: i64) {
        self.note_arrival(received_at_ms);
    }

    /// Only the live stream counts, once the transport says it connected: a
    /// REST snapshot or backfill drained while it connects is history, and
    /// neither ends a pause nor freshens the tape.
    fn note_arrival(&mut self, received_at_ms: i64) {
        if self.replay.is_none() && self.feed_connection == FeedConnectionState::Connected {
            let newest = self
                .latest_arrival_ms
                .map_or(received_at_ms, |at| at.max(received_at_ms));
            self.latest_arrival_ms = Some(newest);
        }
    }

    /// Book one live print received at `received_at_ms`; off a recording,
    /// queue its drain-start stamp for [`Self::end_drain`].
    pub fn observe_live_trade(&mut self, received_at_ms: i64, trade: &quantick_engine::Trade) {
        self.quote.observe_live(trade.price);
        let trade_ms = trade.timestamp_ms;
        self.latest_trade_latency_ms = quantick_engine::feed_lag_ms(received_at_ms, Some(trade_ms));
        self.latest_trade_ms = Some(trade_ms);
        self.live_trades += 1;
        self.note_arrival(received_at_ms);
        // A recording's drain is not live intake; its sibling figures say so too.
        if self.replay.is_none() {
            self.drain_prints.push(received_at_ms);
        }
    }

    /// The drain ended at `now_ms`: each live print it carried records its
    /// drain time.
    pub fn end_drain(&mut self, now_ms: i64) {
        for received_at_ms in self.drain_prints.drain(..) {
            self.drain_time.record(received_at_ms, now_ms);
        }
    }

    /// Where this feed's delay is being spent: the forced split, else the
    /// provider's. `None` while replaying and on a provider that cannot cut
    /// its chain.
    #[must_use]
    pub fn latency_split(&self) -> Option<FeedLatency> {
        if self.replay.is_some() {
            return None;
        }
        self.forced_latency.or(self.feed_latency)
    }

    /// Delay observed when the newest live trade reached the UI, frozen
    /// between prints ([`Self::tape_age_at`] is the one that ages). `None`
    /// while replaying: a recording's arrival latency is not known.
    #[must_use]
    pub fn trade_arrival_ms(&self) -> Option<i64> {
        if self.replay.is_some() {
            return None;
        }
        // Never the forced split's figure: this measurement reaches the log,
        // the feed scope and the health view unlabelled, so an invented value
        // here would be unlabelled inferred data.
        self.latest_trade_latency_ms
    }

    /// How old the newest trade or book event (`book_last_event_ms`) is as of
    /// `now_ms`, so a thin tape with a live book is not stale. `None` while
    /// replaying and before anything arrived.
    #[must_use]
    pub fn tape_age_at(&self, book_last_event_ms: Option<i64>, now_ms: i64) -> Option<i64> {
        if self.replay.is_some() {
            return None;
        }
        let newest = match (self.latest_trade_ms, book_last_event_ms) {
            (Some(trade), Some(book)) => Some(trade.max(book)),
            (trade, book) => trade.or(book),
        }?;
        Some(now_ms.saturating_sub(newest).max(0))
    }

    /// The file the recording playing comes from, while one does.
    #[must_use]
    pub fn replay_path(&self) -> Option<&Path> {
        (self.replay.as_ref()).map(|replay| replay.session.path.as_path())
    }

    /// The header of the recording playing, if one is.
    #[must_use]
    pub fn recording_header(&self) -> Option<&FileHeader> {
        self.replay.as_ref().map(|replay| &replay.session.header)
    }

    /// How a recorded session says its sides were decided, while one is
    /// playing: the data-honesty label the status bar shows for a replay.
    #[must_use]
    pub fn replay_side_note(&self) -> Option<String> {
        Some(match self.recording_header()?.side_source.as_deref() {
            Some(source) => format!("side: {source}"),
            None => "side: not recorded".to_owned(),
        })
    }
}

#[cfg(test)]
#[path = "feed_state_tests.rs"]
mod tests;
