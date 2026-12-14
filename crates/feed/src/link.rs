//! One consumer's live link to a running feed: the channels it drains, what
//! the transport last said, and the readings taken off the tape as it arrives.
//!
//! The desktop tab holds one and replaces its channels on every attach — a
//! reconnect, a reload, a market switch, a replay opened or closed. Everything
//! here is plain state over the [`FeedHandle`] it was built from; the wall
//! clock is always handed in, so the judgements below stay deterministic.

use quantick_sources::link_request::{Delivery, LinkRequest};
use quantick_sources::notice_report::{NoticeAction, RollNote};
use quantick_sources::recovery::{AutoRoll, Stall};
use quantick_sources::seams::TimelineSeams;
use quantick_sources::stall::{self, ForcedStall, StallInput};
use quantick_sources::sync::{
    self as feed_sync, Desync, LinkState, SyncInput, SyncLimits, SyncWatch,
};
use tokio::sync::{mpsc, watch};

use crate::config::{FeedCapabilities, ProviderKind};
use crate::{
    DepthEvent, FeedCommand, FeedConnectionState, FeedEvent, FeedHandle, FeedIntegrity,
    FeedLatency, FeedNotice, ReplayLink,
};

/// The attention a session whose event channel closed reports.
pub const FEED_ENDED_HEADLINE: &str = "the feed ended - no more prints will arrive";
/// What the trader does about it: a new session.
pub const FEED_ENDED_NEXT_STEP: &str = "Reconnect to start a new feed session.";

/// Why a tab shows another contract than it was opened on: it rolled off one
/// the venue no longer lists onto the one its feed config names next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rolled {
    /// The contract the venue does not list.
    pub from: String,
    /// The contract the tab shows now.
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
}

/// The feed half of a tab: its session's channels, notices and transport
/// state, and the newest live trade it has seen.
pub struct FeedLink {
    /// Drained through [`Self::next_event`], which reports a closed channel.
    pub events: mpsc::Receiver<FeedEvent>,
    pub book_events: mpsc::Receiver<DepthEvent>,
    /// Connection trouble the feed wants the user to know about.
    pub notices: mpsc::Receiver<FeedNotice>,
    /// The newest notice, held until the feed says it is over. A feed that
    /// blocks once and then goes quiet has to keep saying so — the chart it
    /// left empty will not.
    pub notice: FeedNotice,
    /// The roll the attach that started this session explains, standing
    /// beside whatever [`Self::notice`] says. Set by the attach that follows
    /// a roll and replaced by the next attach — a switch, a reconnect, a
    /// reload — and by nothing the feed says: progress, a connect, a
    /// reconnect or an attention for the new contract describe the present
    /// and leave the roll that led there true.
    pub rolled: Option<Rolled>,
    /// Whether this tab, opened from a saved workspace, rolls itself off a
    /// contract [`Self::notice`] says the venue no longer lists, and the roll
    /// on offer. Kept across attaches: the roll it makes is one.
    pub auto_roll: AutoRoll,
    /// Wall clock when the running feed session was attached — the floor for
    /// judging a first connection that never lands.
    pub feed_attached_ms: i64,
    /// Wall clock when [`Self::feed_connection`] last changed.
    ///
    /// The reconnect budget is measured from here rather than from the notice,
    /// because a supervisor that alternates two lines — `Lost`, then `Waiting`,
    /// then `Lost` — changes the notice every few seconds while the transport
    /// stays exactly as broken as it was. Anchored on the notice, that pair
    /// re-stamped the clock forever and the budget never ran out, which is the
    /// failure this whole module exists to end.
    pub connection_since_ms: i64,
    /// How many feed sessions this link has taken over since it opened: one
    /// more on every attach. Read by `feed.status` so a client that lost the
    /// answer to `feed.reconnect` or `feed.reload` can see whether the tab
    /// really took a new session, which no other field says.
    feed_generation: u64,
    /// A stall forced by `QUANTICK_FEED_STALL`, for a scripted run that has to
    /// photograph the recovery controls without breaking a real feed.
    ///
    /// Overrides the judgement when set, and set only from the hook — a live
    /// session leaves it `None` and reads the real one, exactly as
    /// [`Self::forced_latency`] does.
    pub forced_stall: Option<ForcedStall>,
    /// The resume floor after a reconnect that kept the timeline, and the
    /// silences no print covers; a reload clears them with the diagnostics.
    pub seams: TimelineSeams,
    /// Cumulative source-message integrity; gaps alone are a bounded view.
    pub feed_integrity: FeedIntegrity,
    /// State reported by the live trade transport, independent from how often
    /// that market prints and from the last observed arrival latency.
    pub feed_connection: FeedConnectionState,
    /// What the running feed can really do, read fresh every frame. The feed
    /// narrows it once a session tells it what the symbol actually offers.
    pub feed_capabilities: watch::Receiver<FeedCapabilities>,
    /// Where this feed's delay is being spent, read fresh every frame.
    ///
    /// A reading rather than an event, so a frame that skipped three samples
    /// sees the newest one instead of a queue. `None` on a provider that
    /// cannot cut its own chain, and until the first sample arrives.
    pub feed_latency: watch::Receiver<Option<FeedLatency>>,
    /// A latency split forced by `QUANTICK_FAKE_LATENCY_SPLIT`, for a scripted
    /// run that has to photograph the readout without a slow venue.
    ///
    /// Overrides the feed's own reading when set, and set only from the hook —
    /// a live session leaves it `None` and reads the real one.
    pub forced_latency: Option<FeedLatency>,
    pub commands: mpsc::Sender<FeedCommand>,
    /// `Some` exactly while a recorded session is this link's source; it is
    /// the one flag the rest of the UI checks, so replay never grows a second
    /// copy of "which mode are we in". Per tab: a recording plays in the tab
    /// that opened it while the others keep streaming, on their own feed
    /// threads and their own clocks.
    pub replay: Option<ReplayLink>,
    pub book: BookLink,
    /// Exchange-to-UI delay measured when the newest live trade arrived.
    /// Stable while the tape is quiet: market inactivity is not transport lag.
    pub latest_trade_latency_ms: Option<i64>,
    /// Timestamp of the newest live trade (epoch ms), for the tape-age
    /// readout. The latency above is an observation frozen at arrival; this
    /// is what wall clock is compared against every frame.
    pub latest_trade_ms: Option<i64>,
    /// What the venue said of this session's price
    /// ([`FeedEvent::DayReference`], [`FeedEvent::PriceDecimals`]) and its
    /// live prints' decimals; reset by an attach, which may change the market.
    pub quote: quantick_sources::day_reference::VenueQuote,
    pub live_trades: u64,
    /// Drain-receipt-to-paper-trading delay of the newest live prints, never
    /// a recording's; reset by [`Self::attach`], so a new feed session starts
    /// its own window.
    pub intake_lag: quantick_operability::intake_lag::IntakeLag,
    /// A session of this link has connected at least once.
    connected_once: bool,
    /// The running session's event channel closed and the end was reported.
    ended_reported: bool,
    /// When new entries paused on this link, kept across attaches.
    sync_watch: SyncWatch,
    /// Wall clock when the newest live print or book event of this session
    /// arrived here: the entry pause ages the tape from it, never from a
    /// venue stamp a clock offset would skew.
    latest_arrival_ms: Option<i64>,
}

impl FeedLink {
    /// A link on the freshly spawned `feed`, attached at `now_ms`.
    #[must_use]
    pub fn new(feed: FeedHandle, now_ms: i64) -> Self {
        Self {
            events: feed.events,
            book_events: feed.book_events,
            notices: feed.notices,
            notice: FeedNotice::Clear,
            rolled: None,
            feed_attached_ms: now_ms,
            connection_since_ms: now_ms,
            feed_generation: 0,
            forced_stall: crate::stall::forced_from_env(),
            seams: TimelineSeams::with_demo(crate::demo_gap_ms()),
            feed_integrity: FeedIntegrity::default(),
            feed_connection: FeedConnectionState::Connecting,
            feed_capabilities: feed.capabilities,
            feed_latency: feed.latency,
            forced_latency: crate::forced_latency_split(),
            commands: feed.commands,
            replay: feed.replay,
            book: BookLink::default(),
            latest_trade_latency_ms: None,
            latest_trade_ms: None,
            quote: Default::default(),
            live_trades: 0,
            intake_lag: Default::default(),
            auto_roll: AutoRoll::default(),
            connected_once: false,
            ended_reported: false,
            sync_watch: SyncWatch::default(),
            latest_arrival_ms: None,
        }
    }

    /// Take over a freshly spawned feed at `now_ms`: channels, capabilities,
    /// commands and replay link in one move.
    ///
    /// The old feed's trouble is not the new feed's, so the notice and the
    /// transport state start clean — switching away from a blocked source must
    /// not leave its instruction on screen. A roll off an unlisted contract
    /// leaves its explanation in [`Self::rolled`], and any other attach
    /// takes it away.
    pub fn attach(&mut self, handle: FeedHandle, now_ms: i64) {
        self.feed_generation = self.feed_generation.saturating_add(1);
        self.events = handle.events;
        self.book_events = handle.book_events;
        self.notices = handle.notices;
        self.feed_capabilities = handle.capabilities;
        self.feed_latency = handle.latency;
        self.notice = FeedNotice::Clear;
        self.rolled = self
            .auto_roll
            .take_rolled()
            .map(|(from, to)| Rolled { from, to });
        self.feed_attached_ms = now_ms;
        self.connection_since_ms = self.feed_attached_ms;
        self.feed_connection = FeedConnectionState::Connecting;
        self.commands = handle.commands;
        self.replay = handle.replay;
        self.book.channel_closed_reported = false;
        self.ended_reported = false;
        self.intake_lag.clear();
        self.latest_arrival_ms = None;
        self.quote = Default::default();
    }

    /// Put the tab's `request` on the command channel as this host's
    /// command, without waiting; say what the channel did with it.
    pub fn request(&self, request: LinkRequest) -> Delivery {
        match self.commands.try_send(request.into()) {
            Ok(()) => Delivery::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Delivery::Busy,
            Err(mpsc::error::TrySendError::Closed(_)) => Delivery::Gone,
        }
    }

    /// Forget what this link recorded about the timeline it fed — its gaps,
    /// its integrity count and its resume floor — when that timeline is
    /// thrown away by a market switch or a reload.
    pub fn forget_timeline(&mut self) {
        self.seams.forget();
        self.feed_integrity = FeedIntegrity::default();
    }

    /// How many feed sessions this link has taken over since it opened.
    #[must_use]
    pub fn feed_generation(&self) -> u64 {
        self.feed_generation
    }

    /// Drain the notice channel as of `now_ms`, keeping only the newest.
    ///
    /// Level-triggered rather than queued: only the latest state matters, and
    /// a burst of bridge output must not queue up cards to show one by one.
    /// A closed channel (a feed with nothing to report) simply yields nothing.
    ///
    /// A contract the venue does not list stays named through the retries
    /// until a session connects or another attention replaces it: an
    /// attention names its own contract or none, so the roll off it never
    /// outlives the report it answers. A roll's explanation is not a notice:
    /// it stands in [`Self::rolled`], beside every notice this drains.
    pub fn drain_notices_at(&mut self, now_ms: i64) {
        while let Ok(notice) = self.notices.try_recv() {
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
            self.notice = next;
        }
    }

    /// The running session's next event, or `None` once nothing is waiting.
    ///
    /// An empty channel is a quiet feed. A closed one is a feed thread that
    /// is gone and will deliver nothing more: that is a fact, not a stall's
    /// inference, so it is reported once per session as an attention notice
    /// every surface already shows, and logged under `symbol`. An attention
    /// the provider already raised stands: its reason is the better one.
    pub fn next_event(&mut self, symbol: &str) -> Option<FeedEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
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

    /// Move the transport to `state`, stamping when it got there.
    ///
    /// Only a real transition stamps: a provider that reports the same state
    /// twice has not changed anything, and treating it as a change would reset
    /// the budget measured from it.
    pub fn set_connection(&mut self, state: FeedConnectionState, now_ms: i64) {
        if self.feed_connection != state {
            self.feed_connection = state;
            self.connection_since_ms = now_ms;
        }
        self.connected_once |= state == FeedConnectionState::Connected;
    }

    /// This link's judgement about a feed that has stopped delivering, or
    /// `None` while it is merely slow.
    ///
    /// Deterministic: the caller supplies wall clock and the tape's age, as
    /// [`Self::tape_age_at`] reads it. `transport` says whether the running
    /// source has a transport to recover at all. The decision itself lives in
    /// [`quantick_sources::stall`] and touches no clock at all.
    #[must_use]
    pub fn stall_at(
        &self,
        provider: ProviderKind,
        provider_name: &str,
        transport: bool,
        tape_age_ms: Option<i64>,
        now_ms: i64,
    ) -> Option<Stall> {
        if let Some(forced) = self.forced_stall {
            return Some(forced.stall(provider, provider_name));
        }
        stall::assess(
            &StallInput {
                notice: &self.notice,
                connection_since_ms: self.connection_since_ms,
                connection: self.feed_connection,
                tape_age_ms,
                attached_ms: self.feed_attached_ms,
                provider,
                provider_name,
                replaying: self.replay.is_some() || !transport,
            },
            now_ms,
        )
    }

    /// Whether new entries pause on this link as of `now_ms`: the judgement
    /// is [`quantick_sources::sync`]'s; this gathers the link's own readings and logs
    /// each edge of the pause. `symbol` names the tab in the log; `offline`
    /// is the chart's latched stall. The transport is up only once the feed
    /// says it connected; a snapshot or backfill on the way does not count.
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
        let transport = self.feed_capabilities.borrow().transport;
        let desync = feed_sync::assess(&SyncInput {
            replaying: self.replay.is_some() || !transport,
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
            let intake = self.intake_lag.summary();
            feed_sync::log_change(change, desync.as_ref(), symbol, intake);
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

    /// Book one live print received at `received_at_ms`, as the window hands
    /// it to its owners: the arrival delay, the tape-age stamp, the count and,
    /// off a recording, one intake-lag sample read now — the moment paper
    /// trading, the first live-trade stage, runs.
    pub fn observe_live_trade(&mut self, received_at_ms: i64, trade: &quantick_engine::Trade) {
        self.quote.observe_price(trade.price);
        let now_ms = crate::clock::wall_clock_ms();
        self.observe_live_trade_at(received_at_ms, trade.timestamp_ms, now_ms);
    }

    fn observe_live_trade_at(&mut self, received_at_ms: i64, trade_ms: i64, now_ms: i64) {
        self.latest_trade_latency_ms = quantick_engine::feed_lag_ms(received_at_ms, Some(trade_ms));
        self.latest_trade_ms = Some(trade_ms);
        self.live_trades += 1;
        self.note_arrival(received_at_ms);
        // A recording's drain is not live intake; its sibling figures say so too.
        if self.replay.is_none() {
            self.intake_lag.record(received_at_ms, now_ms);
        }
    }

    /// Where this feed's delay is being spent: the hook's forced split, else
    /// the provider's own. `None` while replaying — a recording's prints are
    /// as old as the day they were captured — and on a provider that cannot
    /// cut its chain.
    #[must_use]
    pub fn latency_split(&self) -> Option<FeedLatency> {
        if self.replay.is_some() {
            return None;
        }
        self.forced_latency.or(*self.feed_latency.borrow())
    }

    /// Delay observed when the newest live trade reached the UI.
    ///
    /// `None` while a session is replaying: those prints are as old as the day
    /// they were recorded, so their original arrival latency is unavailable.
    ///
    /// This figure freezes between prints — it is an observation, not a
    /// measurement of now. [`Self::tape_age_at`] is the one that ages.
    #[must_use]
    pub fn trade_arrival_ms(&self) -> Option<i64> {
        if self.replay.is_some() {
            return None;
        }
        // Never the forced split's figure. This is a *measurement* — it reaches
        // the log as APP_HIGH_TRADE_LAG, the control feed scope and the health
        // view, none of which carry a marker saying a capture run invented it,
        // and inferred data that is not labelled as such is the one thing this
        // repo does not ship. The hook drives the readout through the latency
        // port instead, where every consumer already knows the figure is the
        // feed's own and not the chart's.
        self.latest_trade_latency_ms
    }

    /// How old the newest event on the tape is, as of `now_ms`.
    ///
    /// Takes the newer of the trade stream and `book_last_event_ms`, the
    /// book's newest event, so a symbol with depth but a thin tape is not
    /// called stale while its book is live. `None` while replaying, and before
    /// anything has arrived — nothing to be stale about yet.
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

    /// The header of the recording playing, if one is.
    #[must_use]
    pub fn recording_header(&self) -> Option<&quantick_replay::format::FileHeader> {
        self.replay.as_ref().map(|link| &link.session.header)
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

impl quantick_replay::clock::ReplayTransport for FeedLink {
    fn is_replaying(&self) -> bool {
        self.replay.is_some()
    }
    fn send_control(&mut self, control: crate::ReplayControl) -> bool {
        // A dropped click is not worth a retry queue: the worker drains
        // commands every 8 ms, so a full channel means the click was already
        // superseded. A control call hears it as a retryable refusal.
        let Err(e) = self.commands.try_send(FeedCommand::Replay(control)) else {
            return true;
        };
        tracing::debug!(target: "quantick::feed", event_code = "REPLAY_COMMAND_DROPPED", reason = %e, "transport command not queued");
        false
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
