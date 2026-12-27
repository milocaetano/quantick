//! The words a feed says to the chart it serves: [`FeedEvent`] and the
//! continuity evidence ([`FeedContinuity`], [`FeedGap`], [`FeedIntegrity`])
//! it carries, and the transport's state and notices ([`FeedConnectionState`],
//! [`FeedNotice`]).
//!
//! Contract: pure, clock-free data. The feed host in `quantick-feed` owns the
//! channel, the threads and the runtime that send these; living below that
//! host lets a headless consumer such as `quantick-session` match on a feed's
//! events without linking its network stack.

use quantick_engine::{Bar, Trade};

use crate::config;
use crate::history_reach;
use crate::ohlcv::OhlcvSlice;
#[cfg(doc)]
use crate::{
    day_reference::VenueQuote,
    ohlcv::{OHLCV_BASE_INTERVAL_MS, OHLCV_DAILY_INTERVAL_MS},
};

/// A message from the feed thread to the UI, tagged by source so the chart can
/// label backfilled vs live data honestly.
pub enum FeedEvent {
    /// The whole backfilled history, delivered as one batch.
    Backfilled(Vec<Trade>),
    /// Older history pulled on demand, to prepend in front of what's loaded.
    /// Empty when the request finished with nothing to prepend (no older
    /// history, or the fetch failed) — the reply itself is the signal that
    /// loading ended.
    HistoryPrepended(Vec<Trade>),
    /// Older trades the chart never asked for: the rest of the opening session,
    /// arriving behind the slice the chart first painted.
    ///
    /// Prepended exactly like [`HistoryPrepended`](Self::HistoryPrepended) and
    /// deliberately **not** it, because that event is a *reply*. Arriving as
    /// one, an opening slice would stop the loading indicator a `+ older`
    /// press raised and hand the trader's own history campaign a page it did
    /// not fetch — the run would spend its budget on work it never asked for
    /// and could declare itself finished on tape it did not pull.
    ///
    /// A feed that fills a chart in behind the trader must therefore be able
    /// to say so, and this is that word.
    OpeningPrepended {
        /// The older trades, ascending.
        trades: Vec<Trade>,
        /// Slices still to come after this one, when the source said. `None`
        /// from a source that does not count them; never a promise, since a
        /// session can end mid-fill.
        remaining: Option<u64>,
    },
    /// One live trade.
    Live(Trade),
    /// Source continuity evidence, ordered before the later data it qualifies.
    /// Never changes the trade tape or manufactures missing prints.
    Continuity(FeedContinuity),
    /// Several live trades received or released together.
    ///
    /// A replay at 50× can release hundreds of prints between two frames, and a
    /// per-trade channel message for each is pure overhead on both ends. The UI
    /// treats a batch exactly as the trades in it, in order.
    LiveBatch(Vec<Trade>),
    /// A new reading of the venue's session deal counter, on the tape's own
    /// clock, sent ahead of the prints it stamps.
    ///
    /// Consumed by the chart's deal bars ([`quantick_engine::DealBarBuilder`]
    /// joins prints to readings by time) and by the deal recorder; every
    /// other consumer ignores it. Only a feed whose capabilities say
    /// `deal_counter` ever sends one.
    DealCounter(quantick_engine::DealSample),
    /// Discard everything loaded and start over from an empty chart.
    ///
    /// Sent when a source rewinds — seeking a replay backwards, for instance.
    /// Bars that were already closed cannot be un-closed, so the honest answer
    /// is to rebuild from the new position rather than patch the series.
    Reset,
    /// Venue-native candle history, answering one `FeedCommand::FetchOhlcv`
    /// (in `quantick-feed`) — in one reply, or in a run of them from the
    /// newest part of the span backwards.
    ///
    /// Empty means the request finished with nothing: the venue has no history
    /// for this symbol, the provider does not serve candles, or the fetch
    /// failed. As with [`HistoryPrepended`](Self::HistoryPrepended), the
    /// closing reply is the signal that loading ended — a provider that stayed
    /// silent would strand a spinner forever, and [`OhlcvSlice`] is what says
    /// which reply is the closing one.
    ///
    OhlcvHistory {
        /// The interval each bar covers: [`OHLCV_BASE_INTERVAL_MS`] or
        /// [`OHLCV_DAILY_INTERVAL_MS`], as served — which is not always as
        /// asked, since a provider without daily candles answers a daily
        /// request in minutes. Tagged rather than assumed: a consumer
        /// resampling these must never have to guess what it is resampling
        /// *from*.
        interval_ms: i64,
        /// Closed candles, ascending by `open_time`, deduplicated.
        ///
        /// These are venue candles, not engine bars replayed from trades: see
        /// the mapping rules on `FeedCommand::FetchOhlcv` for what that costs
        /// in fidelity. In a sliced answer these are the candles of *this*
        /// slice's window only, and every later slice is strictly older.
        bars: Vec<Bar>,
        /// Where this reply sits in the run answering the request.
        slice: OhlcvSlice,
    },
    /// Prints a feed recovered for a hole in a chart it already serves, left
    /// by a reconnect or between the opening history and the live tape: newer than everything the chart holds, older than the
    /// live tape that follows, ascending, both seams already deduplicated.
    ///
    /// History, not live: the market made them while nobody was listening.
    /// They build bars and move the paper *mark* and nothing else — no fill,
    /// no strategy, no alarm, no arrival-latency reading — exactly as
    /// [`Backfilled`](Self::Backfilled) history does. The feed owns the seam,
    /// so no resume floor applies to them. A reconnect's refill
    /// also reports itself; see [`RefillStatus`](Self::RefillStatus).
    Refilled(Vec<Trade>),
    /// Where the feed's refill of a reconnect hole stands, ordered with the
    /// prints it qualifies: `Filling` ahead of everything held behind it, the
    /// final state after the refilled prints. Only a feed that refills sends
    /// one; see [`config::TapeBackfill`].
    RefillStatus(config::TapeBackfill),
    /// The price the venue says this market's day is measured from: a
    /// crypto venue's 00:00 UTC daily open, an exchange's previous
    /// settlement, each windowed to the prints it holds for. Sent when the
    /// venue supplies one and again when it changes; a consumer holds it
    /// beside the earlier ones it does not overlap
    /// ([`VenueQuote::hold_day`]), and `None` withdraws them all. A feed whose venue supplies none never sends it, and a
    /// consumer derives none from the tape.
    DayReference(Option<crate::day_reference::DayReference>),
    /// The decimals the venue quotes this market's price in (MT5's `digits`,
    /// Binance's `PRICE_FILTER` tick). Sent once a session by a venue that
    /// says; a feed that cannot tell never sends it.
    PriceDecimals(u32),
    /// The venue's own last price and when it said so. Sent only before the
    /// session's first live print: it says whether the history ends early.
    VenueLast {
        price: rust_decimal::Decimal,
        at_ms: i64,
    },
}

/// Market-time bounds of incomplete source delivery, including reconnects
/// that kept the timeline. Missing source messages may be quotes; this does
/// not assert how many executed trades were lost. Equal bounds can still
/// bracket confirmed missing message IDs.
///
/// `Tab::reconnect_feed` in the application exists so a feed
/// that hiccuped costs the trader nothing: the bars, drawings, indicators,
/// armed strategies and any open paper position all survive the new session.
/// What cannot survive is the market that traded while nobody was listening,
/// and the honesty rule is explicit about it — inferred or incomplete data is
/// labelled as such, never silently patched. So the hole is recorded here and
/// drawn on the chart at the seam it falls in, rather than closed by butting
/// the two halves of the session against each other as if nothing happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedGap {
    /// Timestamp of the last ordered source message or print before the gap.
    pub from_ms: i64,
    /// Timestamp of the source message or resumed print after the gap.
    pub to_ms: i64,
}

impl FeedGap {
    /// The silence as a history run reads it: a stretch the feed marked as
    /// lost, which is not a session close.
    #[must_use]
    pub const fn outage(self) -> history_reach::Outage {
        history_reach::Outage {
            from_ms: self.from_ms,
            to_ms: self.to_ms,
        }
    }

    /// How long nothing was heard, in milliseconds.
    #[must_use]
    pub fn duration_ms(self) -> i64 {
        self.to_ms.saturating_sub(self.from_ms).max(0)
    }

    /// Exact market-time span for a gap caption, including subsecond loss.
    /// Unlike a staleness hint, confirmed bounds must not round down to zero.
    #[must_use]
    pub fn duration_label(self) -> String {
        let ms = self.duration_ms();
        if ms < 1_000 {
            format!("{ms} ms")
        } else if ms % 3_600_000 == 0 {
            format!("{} h", ms / 3_600_000)
        } else if ms % 60_000 == 0 {
            format!("{} min", ms / 60_000)
        } else if ms % 1_000 == 0 {
            format!("{} s", ms / 1_000)
        } else {
            format!("{}.{:03} s", ms / 1_000, ms % 1_000)
        }
    }
}

/// The shortest silence worth marking, in milliseconds.
///
/// A reconnect always costs *something* — spawning a thread, opening a socket,
/// the bridge's own handshake — and a mark for every one of them would be
/// noise on the chart that taught the trader to stop reading marks. Five
/// seconds is longer than the recovery path takes when it works and shorter
/// than any silence a trader would want unlabelled.
pub const MIN_MARKED_GAP_MS: i64 = 5_000;

/// How many gaps one tab remembers.
///
/// Bounded because nothing else bounds it: a session left reconnecting on a
/// dead terminal could otherwise grow this list for hours. The newest are the
/// ones on screen, so the oldest is what falls off.
pub const MAX_REMEMBERED_GAPS: usize = 32;

/// The most refilled prints ([`FeedEvent::Refilled`]) a chart takes in one
/// drain. A refill can bring hundreds of thousands of prints at once; taken
/// in one frame they freeze the window, so the rest waits in the channel —
/// in order, ahead of the live tape behind it — for the next frame.
pub const REFILL_PRINTS_PER_DRAIN: usize = 16_384;

/// The trades in `batch` the chart has not already seen, given the market time
/// it had already reached.
///
/// Every feed session replays a recent window when it connects — that is what
/// makes a reconnect useful — so resuming onto a timeline that was kept means
/// the overlap arrives a second time. Ids cannot separate the two: the
/// MetaTrader bridge restarts its synthetic ids on every session, and the only
/// key stable across sessions is time. So the rule `quantick-feed-mt5` already
/// applies *within* a session is applied here across one, and for every
/// provider: strictly newer than what the chart holds, or it is overlap.
///
/// A print sharing the floor's own millisecond is dropped with the rest.
/// Losing one same-millisecond tick to a reconnect is honest; silently
/// inflating a bar with a print it already counted is not.
///
/// `batch` must be ordered by timestamp, which every feed's batches are.
#[must_use]
pub fn past_resume_floor(batch: &[Trade], floor_ms: i64) -> &[Trade] {
    &batch[batch.partition_point(|trade| trade.timestamp_ms <= floor_ms)..]
}

/// A source-message anomaly, never a fabricated trade or a fill estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedContinuity {
    /// Market-time bounds when both sides are known and ordered. Equal
    /// timestamps can still bracket missing messages.
    pub gap: Option<FeedGap>,
    /// Known missing source messages (Binance aggregates or MT5 wire ticks).
    /// MT5 ticks can be quotes, so this is not a count of lost trades.
    /// `None` means an interruption with unknown loss.
    pub missing_messages: Option<u64>,
    /// A repeated/backwards source ID, separate from a missing interval.
    pub non_monotonic: bool,
}

impl FeedContinuity {
    /// A stretch no recording covers (the source was not running): a gap of unknown loss.
    #[must_use]
    pub const fn unrecorded(gap: FeedGap) -> Self {
        Self {
            gap: Some(gap),
            missing_messages: None,
            non_monotonic: false,
        }
    }
}

/// Cumulative diagnostics survive eviction from the bounded on-chart gap list.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FeedIntegrity {
    /// Anomalies, including unknown interruptions and non-monotonic IDs.
    pub anomalies: u64,
    /// Source IDs skipped on forward arrivals, not an estimate of lost trades.
    /// A later out-of-order arrival does not erase the historical diagnostic.
    pub missing_messages: u64,
    /// Interruptions whose missing-message count cannot be established.
    pub unknown_loss: u64,
    /// Repeated or backwards source IDs.
    pub non_monotonic: u64,
    /// The feed's refill of its last reconnect hole, as it last reported:
    /// whether the hole was filled or how much of it stays a gap.
    pub last_refill: Option<config::TapeBackfill>,
}

impl FeedIntegrity {
    /// Incorporate exactly one ordered source diagnostic using bounded state.
    pub fn observe(&mut self, event: FeedContinuity) {
        self.anomalies = self.anomalies.saturating_add(1);
        if let Some(missing) = event.missing_messages {
            self.missing_messages = self.missing_messages.saturating_add(missing);
        } else {
            self.unknown_loss = self.unknown_loss.saturating_add(1);
        }
        self.non_monotonic = self
            .non_monotonic
            .saturating_add(u64::from(event.non_monotonic));
    }

    /// The feed was replaced by a fresh one on the same chart. A refill the
    /// old feed was running died with it and will never report again — the
    /// new feed refills the hole from the chart's own seam — so `filling`
    /// would be a promise nobody keeps. A finished report stays true.
    pub fn feed_replaced(&mut self) {
        if self
            .last_refill
            .is_some_and(|refill| refill.state == config::BackfillState::Filling)
        {
            self.last_refill = None;
        }
    }
}

/// Provider-neutral state of the live trade transport.
///
/// This is deliberately independent from trade arrival latency: a quiet market
/// says nothing about whether a socket is connected, and a latency observation
/// made before a disconnect must not keep the status bar green.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedConnectionState {
    /// The selected feed has not established its first session yet.
    Connecting,
    /// A previously established session ended and its reconnect loop is active.
    Reconnecting,
    /// The provider confirmed that the live trade transport is established.
    Connected,
}

impl FeedConnectionState {
    /// The wire word the feed snapshot and the agent's view say.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Reconnecting => "reconnecting",
            Self::Connected => "connected",
        }
    }
}

/// What a feed wants the person watching the chart to know.
///
/// A feed that cannot deliver trades knows *why* — the terminal is closed, a
/// package is missing, the contract does not exist. Before this channel that
/// reason only ever reached a log file, and the chart stayed blank with a
/// faint "connecting" dot: honest, but useless to anyone not reading stderr.
///
/// [`Connected`](Self::Connected) and [`Reconnecting`](Self::Reconnecting) are
/// explicit transport transitions. The other variants are presentation only:
/// [`Working`](Self::Working) is the feed's own business, still in progress;
/// [`Attention`](Self::Attention) needs a human, and always carries the one
/// next step in plain words. Keeping those roles separate prevents unrelated
/// supervisor output from changing a healthy connection's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedNotice {
    /// The live trade transport is established.
    ///
    /// This is a control signal rather than a card: the app clears any
    /// connection-progress notice and marks the provider-neutral transport
    /// connected without waiting for a trade to infer it.
    Connected,
    /// A previously established live transport ended and is reconnecting.
    ///
    /// Like [`Connected`](Self::Connected), this explicitly drives the
    /// provider-neutral connection state. The headline can also explain an
    /// empty chart while the reconnect loop is working.
    Reconnecting {
        /// One line, e.g. `Hyperliquid disconnected — reconnecting`.
        headline: String,
    },
    /// Whatever was being reported is over; the chart speaks for itself now.
    Clear,
    /// A step is under way and needs nobody: connecting, waiting, retrying.
    Working {
        /// One line, e.g. `starting the MetaTrader bridge`.
        headline: String,
    },
    /// Something needs the person watching — a closed terminal, a missing
    /// package, a contract this account cannot see.
    Attention {
        /// What went wrong, in the user's terms.
        headline: String,
        /// The single next step to fix it.
        next_step: String,
        /// The contract the venue said it does not list, from the provider's
        /// structured report: what a configured contract roll starts from.
        unlisted: Option<String>,
    },
}

impl FeedNotice {
    /// Stable classification and text-presence flags for privacy-preserving
    /// diagnostics. The caller owns its disclosure policy and serialization.
    #[must_use]
    pub fn summary(&self) -> (&'static str, bool, bool) {
        match self {
            Self::Connected => ("connected", false, false),
            Self::Reconnecting { .. } => ("reconnecting", true, false),
            Self::Clear => ("clear", false, false),
            Self::Working { .. } => ("working", true, false),
            Self::Attention { .. } => ("attention", true, true),
        }
    }

    /// Shorthand for an explicit reconnecting transport transition.
    #[must_use]
    pub fn reconnecting(headline: impl Into<String>) -> Self {
        Self::Reconnecting {
            headline: headline.into(),
        }
    }

    /// Shorthand for a step in progress.
    #[must_use]
    pub fn working(headline: impl Into<String>) -> Self {
        Self::Working {
            headline: headline.into(),
        }
    }

    /// Shorthand for something that needs a human.
    #[must_use]
    pub fn attention(headline: impl Into<String>, next_step: impl Into<String>) -> Self {
        Self::Attention {
            headline: headline.into(),
            next_step: next_step.into(),
            unlisted: None,
        }
    }

    /// An attention notice that also names, as data, the contract the venue
    /// does not list — `None` keeps it a plain [`Self::attention`].
    #[must_use]
    pub fn with_unlisted(self, symbol: Option<String>) -> Self {
        match self {
            Self::Attention {
                headline,
                next_step,
                ..
            } => Self::Attention {
                headline,
                next_step,
                unlisted: symbol,
            },
            other => other,
        }
    }

    /// The contract the venue reported it does not list, when this notice
    /// says so: the one a roll starts from.
    #[must_use]
    pub fn unlisted_symbol(&self) -> Option<&str> {
        match self {
            Self::Attention { unlisted, .. } => unlisted.as_deref(),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "feed_event_tests.rs"]
mod tests;
