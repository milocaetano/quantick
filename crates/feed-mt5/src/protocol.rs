//! The QuantickBridge wire protocol: newline-delimited JSON over a local TCP
//! socket.
//!
//! The stream is bridge → feed for everything the terminal *volunteers*, and
//! feed → bridge for the one thing it has to be *asked* for: ticks older than
//! what the chart already holds ([`FeedMsg::LoadOlder`]). A bridge that never
//! reads its socket is unaffected — it simply does not declare
//! [`Hello::history_paging`], and the feed never writes.
//!
//! This module is the pure, deterministic codec layer: one text line in, one
//! [`BridgeMsg`] out; one [`FeedMsg`] in, one text line out. No I/O, no clocks,
//! no state — fully unit-testable. The full protocol contract (message order,
//! field semantics, versioning) lives in `bridge/mt5/PROTOCOL.md`; this file is
//! its executable counterpart.
//!
//! Prices travel as strings (exact decimal digits, formatted by the bridge with
//! the symbol's `digits`), mirroring how Binance ships prices — no float
//! round-trips between the terminal and the engine.

use serde::{Deserialize, Serialize};

/// The protocol schema version this decoder understands. A bridge announcing a
/// different `schema` in its hello is refused — never half-parsed.
///
/// Depth of Market arrived as *optional* fields inside this same version
/// rather than as a version bump: a bridge that predates it simply declares no
/// [`book_levels`](Hello::book_levels), keeps streaming ticks, and the chart
/// says the book is unavailable. Forcing every existing terminal to recompile
/// its EA to keep charting trades would be a worse trade than that.
pub const SCHEMA_VERSION: u32 = 1;

/// MQL5 `MqlTick.flags` bits (shared vocabulary with the bridge). Real feeds
/// set bits beyond these (bit 1024 is routinely seen on B3); unknown bits are
/// ignored, never an error.
pub mod flags {
    /// Bid price changed.
    pub const BID: u32 = 2;
    /// Ask price changed.
    pub const ASK: u32 = 4;
    /// Last (trade) price changed.
    pub const LAST: u32 = 8;
    /// Volume changed.
    pub const VOLUME: u32 = 16;
    /// The trade's aggressor was a buyer.
    pub const BUY: u32 = 32;
    /// The trade's aggressor was a seller.
    pub const SELL: u32 = 64;
}

/// What the aggressor-side flag bits actually said, before any policy is
/// applied. [`Ambiguous`](AggressorFlag::Ambiguous) (both bits) and
/// [`Absent`](AggressorFlag::Absent) (neither) are real-world cases — some B3
/// brokers stamp every tick `BUY`, which is why the side policy is
/// configurable (see [`crate::map::SideMode`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggressorFlag {
    /// Only the BUY bit is set.
    Buy,
    /// Only the SELL bit is set.
    Sell,
    /// Both BUY and SELL bits are set.
    Ambiguous,
    /// Neither bit is set.
    Absent,
}

/// Decode the aggressor bits of a raw `flags` word.
#[must_use]
pub fn aggressor_from_flags(raw: u32) -> AggressorFlag {
    match (raw & flags::BUY != 0, raw & flags::SELL != 0) {
        (true, false) => AggressorFlag::Buy,
        (false, true) => AggressorFlag::Sell,
        (true, true) => AggressorFlag::Ambiguous,
        (false, false) => AggressorFlag::Absent,
    }
}

/// One message from the bridge. `type` tags the variant on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeMsg {
    /// First message of every session: who is connected and how to interpret
    /// what follows.
    Hello(Hello),
    /// One MT5 tick (quote and/or trade — the flags say which).
    Tick(Tick),
    /// One complete image of the Depth of Market.
    Book(Book),
    /// Periodic liveness signal; also refreshes the server-time offset.
    Heartbeat(Heartbeat),
    /// The ticks that follow are history (from `CopyTicks`), not live.
    BackfillStart {
        /// How many ticks the bridge intends to send, if it knows.
        #[serde(default)]
        count_hint: Option<u64>,
    },
    /// End of the historical block; everything after is live.
    BackfillEnd {},
    /// A block of historical candles follows, one interval per bar.
    ///
    /// Sent after [`BackfillEnd`](Self::BackfillEnd) by a bridge whose hello
    /// declared [`rates`](Hello::rates). MetaTrader's transport is push-only —
    /// there is no back-channel to request anything — so the block arrives
    /// unasked and the feed holds it for whoever asks later.
    RatesStart {
        /// Milliseconds each candle covers (60 000 for the M1 series).
        interval_ms: i64,
        /// How many candles the bridge intends to send, if it knows.
        #[serde(default)]
        count_hint: Option<u64>,
    },
    /// One **batch** of candles, not one candle.
    ///
    /// Ninety days of M1 is tens of thousands of bars, and one line each would
    /// spend the whole block in newline framing. One line each is also not an
    /// option in the other direction: the whole block on a single line would
    /// blow the 64 KiB line cap and take the session down with it. So a `rate`
    /// message carries a bounded batch — see `bridge/mt5/PROTOCOL.md` for the
    /// size arithmetic behind the bound.
    Rate(RateChunk),
    /// End of the candle block.
    RatesEnd {
        /// Whether the bridge knows this block is short of what was asked.
        ///
        /// Set when paging failed after some pages had landed, or when the
        /// block was clipped to the bridge's own cap. **Absent means complete**
        /// — as in every bridge that predates the field — so the flag is
        /// additive within schema 1 like the rest.
        ///
        /// "Complete" is a claim about the *fetch*, not about the span: a
        /// contract younger than the request has fewer candles and is still
        /// complete. The two are different facts and the chart needs both.
        #[serde(default)]
        partial: bool,
    },
    /// A block of ticks *older* than the chart's oldest follows — the answer
    /// to a [`FeedMsg::LoadOlder`], and the one block the feed asked for.
    ///
    /// Deliberately not [`BackfillStart`](Self::BackfillStart). That block is
    /// the session's opening window and arrives unasked exactly once; this one
    /// arrives on demand, repeatedly, and lands *before* everything already
    /// charted rather than after it. A consumer that folded the two would
    /// prepend the opening window on a reconnect and append a paged block to
    /// the live tape — both wrong, and both invisible once the bars are drawn.
    HistoryStart {
        /// How many ticks the bridge intends to send, if it knows.
        #[serde(default)]
        count_hint: Option<u64>,
        /// Whether this block is part of the *opening* history rather than the
        /// answer to a click.
        ///
        /// The opening block is a whole trading session — on B3's mini index, a
        /// million and a half prints and a couple of hundred megabytes. Sent as
        /// one `backfill_start`/`backfill_end` pair that is eleven seconds
        /// during which the chart has nothing on it at all, which a trader
        /// cannot tell apart from a bridge that failed to start. So the newest
        /// slice goes out as the backfill and the rest of the session follows
        /// it, newest-first, in blocks carrying this flag.
        ///
        /// It matters because the two kinds of block answer to different
        /// contracts. A page the consumer *asked* for owes it exactly one
        /// reply, and settling that debt is what stops a spinner; a block
        /// nobody asked for must settle nothing, or one opening slice would
        /// silently answer a click the trader made while the session was still
        /// filling in. `#[serde(default)]` keeps a bridge that predates the
        /// field meaning what it always did: not opening, therefore a reply.
        #[serde(default)]
        opening: bool,
    },
    /// End of the paged block; the ticks between the markers are complete.
    HistoryEnd {
        /// Whether the terminal has nothing older left to serve.
        ///
        /// The honest end of the tape: set when the bridge searched back as far
        /// as the terminal keeps ticks and found none. **Absent means "there may
        /// be more"**, so a bridge predating the field simply never claims the
        /// end — the trader keeps a live button and gets empty blocks, which is
        /// the behaviour without this flag at all.
        ///
        /// Note what it is *not*: an empty block is not by itself the end. A
        /// terminal that failed a page, or one that was still downloading
        /// history, returns nothing and has plenty older — telling the trader
        /// "that is all there is" on the strength of one empty answer would
        /// retire the button over a transient.
        #[serde(default)]
        exhausted: bool,
        /// Blocks of opening history still to come after this one, when the
        /// bridge is sending a session in slices.
        ///
        /// Only meaningful on a block whose start carried
        /// [`BridgeMsg::HistoryStart::opening`]; absent on the answer to a
        /// click, which is one block and has no successor to count. It exists
        /// so the chart can say "filling in the morning, four slices to go"
        /// instead of showing a spinner of unknown length — the difference
        /// between a trader who waits and one who reconnects.
        ///
        /// Never a promise. A session can end mid-fill, and the count is what
        /// the bridge believed when the block left.
        #[serde(default)]
        remaining: Option<u64>,
        /// The oldest instant the walk actually reached, in **server time** —
        /// not the oldest tick sent, the oldest point searched.
        ///
        /// The two differ constantly and the difference is what keeps paging
        /// moving. A stretch of quote-only ticks maps to no trades at all, and
        /// a window that held nothing maps to nothing either; in both cases the
        /// block is empty while the search moved hours. A consumer paging from
        /// its oldest *trade* would ask for the identical window again and
        /// again, and the trader would click forever against a pre-open session
        /// that never yields a print.
        ///
        /// **Absent means "no further than what you got"** — a bridge that
        /// predates the field leaves the consumer paging from its oldest trade,
        /// exactly as before.
        #[serde(default)]
        scanned_to_ms: Option<i64>,
    },
    /// The terminal's settlement reading, sent after the hello and again
    /// whenever the value or the server day changes.
    Settlement(SettlementMsg),
    /// The bridge is going away on purpose (EA removed, terminal closing).
    Bye {
        /// Why, e.g. `"deinit"`.
        reason: String,
    },
}

/// One message from the feed *to* the bridge — the whole of the back-channel.
///
/// Kept a separate enum from [`BridgeMsg`] rather than a shared one because
/// the two directions are not symmetric and never will be: the terminal
/// volunteers ticks, books, candles and heartbeats, and the feed asks for
/// exactly one thing. A shared enum would invite a consumer to match on
/// variants that can only ever arrive from the other side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FeedMsg {
    /// "Send me up to `count` ticks from before `before_ms`."
    ///
    /// Only ever written to a session whose hello declared
    /// [`Hello::history_paging`]; see that field for why silence is not
    /// permission.
    LoadOlder {
        /// How many ticks the chart wants. A bound, not a promise — the bridge
        /// sends what the terminal has and says so with
        /// [`BridgeMsg::HistoryEnd`].
        count: u64,
        /// Exclusive upper bound, in **server time** epoch milliseconds — the
        /// timestamp of the oldest tick the chart holds.
        ///
        /// Server time because every other timestamp in this protocol is, and
        /// a single message in the opposite direction is a poor place to
        /// introduce a second clock. The consumer names the point in UTC and
        /// [`crate::TickMapper::to_server_ms`] converts it, so the offset is
        /// read in the one place that tracks its heartbeat refreshes.
        before_ms: i64,
    },
}

/// Encode one [`FeedMsg`] as the NDJSON line to write to the socket, newline
/// included.
///
/// # Panics
///
/// Never in practice: the enum holds only integers and unit-like tags, so
/// serialization has no failure mode. The `expect` documents that rather than
/// pushing a `Result` no caller could act on.
#[must_use]
pub fn encode_line(msg: &FeedMsg) -> String {
    let mut line = serde_json::to_string(msg).expect("a FeedMsg is plain integers and a tag");
    line.push('\n');
    line
}

/// What a venue actually prints for a symbol — the honest answer to "is there
/// a tape here at all?".
///
/// Exchange-fed instruments print executed trades; broker-quoted CFDs do not.
/// The Tickmill index CFD `US500`, probed on 2026-07-29, sent 100 000
/// consecutive ticks with no LAST bit, no non-zero volume, and
/// `COPY_TICKS_TRADE` returned nothing at all: the broker quotes a price, it
/// does not redistribute the exchange's tape. Charting such a symbol as if it
/// had trades leaves the chart empty; inventing volume for it would be worse.
/// So the bridge declares which world the symbol lives in, and the mapper
/// follows ([`crate::map::TickMapper`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapeKind {
    /// Executed trades are printed: ticks carry LAST and a real traded volume.
    #[default]
    Trades,
    /// Quotes only: bid and ask move, nothing is ever printed as traded.
    Quotes,
}

/// Session preamble. `server_utc_offset_s` is the key honesty field: MT5
/// stamps ticks in *server wall time encoded as epoch*, so true UTC requires
/// subtracting this offset. The bridge computes it live from
/// `TimeTradeServer() - TimeGMT()`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Hello {
    /// Protocol schema version; must equal [`SCHEMA_VERSION`].
    pub schema: u32,
    /// Bridge implementation name (e.g. `"quantick-mt5-bridge"`).
    pub bridge: String,
    /// Bridge implementation version.
    pub bridge_version: String,
    /// The symbol as configured on our side (e.g. `"WIN$N"`).
    pub symbol: String,
    /// The symbol the terminal actually streams (front-month contract).
    pub broker_symbol: String,
    /// Price decimal places; prices on the wire carry exactly this many.
    pub digits: u32,
    /// `server_time - utc`, in seconds (B3 brokers: −10800).
    pub server_utc_offset_s: i64,
    /// Smallest price increment the instrument trades in
    /// (`SYMBOL_TRADE_TICK_SIZE`), as exact decimal digits. B3's mini index
    /// moves in 5-point steps, so a consumer that renders liquidity on a finer
    /// grid would leave every other row permanently empty.
    ///
    /// Absent from bridges older than the Depth of Market support.
    #[serde(default)]
    pub tick_size: Option<String>,
    /// Maximum number of price levels per side this bridge can publish
    /// (`SYMBOL_TICKS_BOOKDEPTH`), when it publishes depth at all.
    ///
    /// `None` means this bridge streams no book: either it predates the
    /// feature or the terminal refused the DOM subscription. It is the honest
    /// signal for "the heatmap has no data here", never an assumed zero.
    #[serde(default)]
    pub book_levels: Option<u32>,
    /// What the venue prints for this symbol.
    ///
    /// Absent — as in every bridge that predates the field, and every fixture
    /// recorded before it — means [`TapeKind::Trades`]: the behaviour every
    /// exchange-fed session has always had, unchanged.
    #[serde(default)]
    pub tape: TapeKind,
    /// Whether this session sends a block of historical candles after its tick
    /// backfill (see [`BridgeMsg::RatesStart`]).
    ///
    /// `None` or `Some(false)` means no candles at all — an older bridge, the
    /// Expert Advisor (which does not implement them), or one told not to send
    /// them. Like [`book_levels`](Self::book_levels) this is the honest signal
    /// for "the time pane has no history here"; the feed reports the absence
    /// instead of waiting for a block that is never coming.
    #[serde(default)]
    pub rates: Option<bool>,
    /// Whether this session reads its socket and answers
    /// [`FeedMsg::LoadOlder`] with a [`BridgeMsg::HistoryStart`] block.
    ///
    /// `None` or `Some(false)` means the transport is push-only for this
    /// session — an older bridge, or one whose terminal cannot serve the
    /// request — and the feed must not write to the socket: a bridge that
    /// never reads would fill its receive buffer and eventually stall the
    /// terminal thread that writes ticks. Absent is therefore not "probably
    /// fine to try", it is a hard "do not".
    #[serde(default)]
    pub history_paging: Option<bool>,
    /// Whether this session stamps its live ticks with the venue's session
    /// deal counter ([`Tick::deals`]).
    ///
    /// Only a trades tape whose terminal reports `SYMBOL_SESSION_DEALS`; a
    /// quoted CFD prints no deals. `None` or `Some(false)` is a session
    /// whose ticks carry no reading — an older bridge, or a venue without a
    /// counter — and a consumer must not wait for one.
    #[serde(default)]
    pub deal_counter: Option<bool>,
}

/// One `settlement` line: the terminal's `SYMBOL_SESSION_PRICE_SETTLEMENT`
/// read at `time_ms`, server time. See `bridge/mt5/PROTOCOL.md` `settlement`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SettlementMsg {
    /// The settlement as an exact decimal string; absent or not positive
    /// when the terminal reports none.
    #[serde(default)]
    pub price: Option<String>,
    /// Server-time epoch milliseconds of the reading.
    pub time_ms: i64,
}

/// A settlement and the prints it is the reference for, in UTC epoch
/// milliseconds, as [`SettlementReadings`] windows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settlement {
    pub price: rust_decimal::Decimal,
    pub from_ms: i64,
    pub until_ms: i64,
}

/// One server day, the span a settlement reading holds for.
pub const SERVER_DAY_MS: i64 = 86_400_000;

impl SettlementMsg {
    /// The reading's price, when it carries a positive one.
    fn positive_price(&self) -> Option<rust_decimal::Decimal> {
        let price: rust_decimal::Decimal = self.price.as_deref()?.trim().parse().ok()?;
        (price > rust_decimal::Decimal::ZERO).then_some(price)
    }
}

/// One bridge session's settlement readings, each given the prints it holds
/// for. The first reading of a server day holds from the reading to the end
/// of that day: a print before it may belong to the session the settlement
/// closed. A value that changes later the same day is the settlement B3
/// published after the close — the next session's reference — so it holds
/// for the whole next server day, and the reading already held keeps its own
/// window. A reading that repeats the price inside the window held for its
/// time keeps that window, so the next morning's reading of a settlement
/// published overnight does not narrow it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SettlementReadings {
    /// The server day of the last priced reading, its price, and the window
    /// it was given in server time.
    last: Option<(i64, rust_decimal::Decimal, (i64, i64))>,
}

impl SettlementReadings {
    /// `reading` windowed against the readings before it, server times
    /// turned to UTC by `to_utc_ms`; `None`, forgetting them, when it
    /// carries no positive price.
    pub fn read(
        &mut self,
        reading: &SettlementMsg,
        to_utc_ms: impl Fn(i64) -> i64,
    ) -> Option<Settlement> {
        let Some(price) = reading.positive_price() else {
            self.last = None;
            return None;
        };
        let (at, day) = (reading.time_ms, reading.time_ms.div_euclid(SERVER_DAY_MS));
        // Saturating: `time_ms` is the bridge's to declare, and the last
        // server day before `i64::MAX` ends past it.
        let day_end = |day: i64| day.saturating_add(1).saturating_mul(SERVER_DAY_MS);
        let window = match self.last {
            Some((_, held, (from, until))) if held == price && (from..until).contains(&at) => {
                (from, until)
            }
            Some((held_day, ..)) if held_day == day => {
                (day_end(day), day_end(day.saturating_add(1)))
            }
            _ => (at, day_end(day)),
        };
        self.last = Some((day, price, window));
        Some(Settlement {
            price,
            from_ms: to_utc_ms(window.0),
            until_ms: to_utc_ms(window.1),
        })
    }
}

/// One tick. `time_ms` is **server-time** epoch milliseconds (see [`Hello`]).
/// `seq` is assigned by the bridge, monotonically from 1 per session — it is a
/// *synthetic* id (MT5 has no exchange trade id), useful for transport-gap
/// detection but not stable across sessions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Tick {
    /// Bridge-assigned session sequence number, from 1.
    pub seq: u64,
    /// Server-time epoch milliseconds (`MqlTick.time_msc`).
    pub time_ms: i64,
    /// Server-time epoch milliseconds when the bridge handed this line over.
    ///
    /// The cut that makes a late tape diagnosable: `sent_ms - time_ms` is the
    /// delay inside MetaTrader and the reader's own arrival minus `sent_ms` is
    /// the delay on the wire. One end-to-end figure cannot tell those apart,
    /// and they have opposite fixes. See [`crate::latency`].
    ///
    /// `None` on a bridge that predates the field — the split is reported as
    /// unavailable rather than as a zero nobody measured.
    #[serde(default)]
    pub sent_ms: Option<i64>,
    /// Bid price, or `"0"` when the feed carries none (common on B3 history).
    pub bid: String,
    /// Ask price, or `"0"` when the feed carries none.
    pub ask: String,
    /// Last trade price, or `"0"` on quote-only ticks.
    pub last: String,
    /// Trade volume in contracts/lots; 0 on quote-only ticks.
    pub volume: u64,
    /// Raw `MqlTick.flags` word (see [`flags`]).
    pub flags: u32,
    /// The venue's session deal counter as the bridge read it for the pump
    /// round that fetched this tick (`SYMBOL_SESSION_DEALS`).
    ///
    /// MetaTrader folds several exchange deals into one tick and keeps no
    /// count per tick; this running total is the only deal count it has.
    /// Every tick of one round carries the same number, and it is at or past
    /// every print it stamps. `None` on history and paged ticks, and on a
    /// bridge older than the field — never a zero nobody read. See
    /// [`crate::DealSampler`] for how the stamps become a sample series.
    #[serde(default)]
    pub deals: Option<u64>,
}

/// One price level on the wire: `["price", "quantity"]`.
///
/// A two-element array rather than an object because a book image repeats it
/// dozens of times per message, many times a second — the field names would be
/// most of the bytes. Both values are exact decimal strings, like tick prices.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireLevel(
    /// Price.
    pub String,
    /// Total resting quantity at that price.
    pub String,
);

/// One complete image of the Depth of Market.
///
/// MT5 has no incremental book protocol: `OnBookEvent` fires and
/// `MarketBookGet` returns the whole visible DOM, with no update ids of any
/// kind. The bridge therefore sends images and the feed diffs them (see
/// [`crate::depth`]); `seq` exists only to detect images lost in transport,
/// and is numbered per session independently of tick `seq`.
///
/// Levels are the *limit* book only. MT5 also reports market-order rows
/// (`BOOK_TYPE_*_MARKET`), which carry no meaningful price and are excluded by
/// the bridge — they are not resting liquidity.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Book {
    /// Bridge-assigned session image number, from 1.
    pub seq: u64,
    /// Server-time epoch milliseconds when the image was taken (see [`Hello`]).
    pub time_ms: i64,
    /// Resting buy levels, in whatever order the terminal returned them.
    pub bids: Vec<WireLevel>,
    /// Resting sell levels, in whatever order the terminal returned them.
    pub asks: Vec<WireLevel>,
}

/// Most candles one [`BridgeMsg::Rate`] line may carry.
///
/// Chosen against the 64 KiB line cap ([`crate::stream::MAX_LINE_BYTES`]),
/// which a longer line does not merely truncate — it ends the session. A row is
/// `[time,"o","h","l","c","v"]`: a 20-character timestamp plus five quoted
/// decimals of at most 22 characters each, with separators, is under 150 bytes
/// even for an instrument quoting eight integer and eight fractional digits.
/// Three hundred of those is ~44 KiB, leaving a third of the cap as headroom
/// for anything this arithmetic did not foresee. `rates_line_stays_under_the_
/// cap` in this module pins it.
pub const MAX_BARS_PER_RATE_LINE: usize = 300;

/// One batch of historical candles.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RateChunk {
    /// The candles in this batch, ascending by time.
    pub bars: Vec<RateRow>,
}

/// One candle on the wire: `[time_ms, open, high, low, close, volume]`.
///
/// A positional array rather than an object because this is the one message
/// that repeats tens of thousands of times in a session — field names would be
/// most of the bytes. Prices and volume travel as decimal **strings**, like
/// every other price in this protocol, so nothing round-trips through a float
/// between the terminal and the engine.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RateRow(
    /// Bucket start, in **server time** epoch milliseconds (see [`Hello`]).
    pub i64,
    /// Open price.
    pub String,
    /// High price.
    pub String,
    /// Low price.
    pub String,
    /// Close price.
    pub String,
    /// Volume over the candle. What that counts depends on the venue: an
    /// exchange tape reports traded size, and a broker-quoted symbol — which
    /// prints nothing at all — reports its tick count, matching the one
    /// synthetic unit per tick the live mapper charts for the same instrument
    /// (see [`TapeKind`]).
    pub String,
);

/// Liveness + offset refresh. A silent bridge (no ticks, no heartbeats) is
/// treated as lost after a timeout.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Heartbeat {
    /// The last tick `seq` sent so far (0 if none yet).
    pub seq_last: u64,
    /// Server-time epoch milliseconds at send.
    pub time_ms: i64,
    /// Total ticks sent this session.
    pub ticks_sent: u64,
    /// Refreshed `server_time - utc` seconds, if the bridge recomputed it.
    #[serde(default)]
    pub server_utc_offset_s: Option<i64>,
}

/// Why a line could not become a [`BridgeMsg`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Not valid JSON, or JSON that doesn't match any message shape.
    Malformed(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Malformed(m) => write!(f, "malformed bridge message: {m}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Decode one NDJSON line into a [`BridgeMsg`].
///
/// # Errors
///
/// Returns [`ParseError::Malformed`] when the line is not valid JSON or does
/// not match any protocol message. Unknown *fields* inside a known message are
/// ignored (forward compatibility); an unknown `type` is an error.
pub fn parse_line(line: &str) -> Result<BridgeMsg, ParseError> {
    serde_json::from_str(line).map_err(|e| ParseError::Malformed(e.to_string()))
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod protocol_tests;
