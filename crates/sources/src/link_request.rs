//! What a tab asks of its feed, typed.
//!
//! Contract: the tab state phrases every command it puts on its feed's
//! channel as one [`LinkRequest`]; the feed host translates it to its own
//! command on the link it owns and answers the [`Delivery`]. Only these
//! requests cross, so the tab never names the host's command type. They live
//! here, below both, because the host ranks below the session that decides
//! them.

use crate::candle_base::CandleAsk;
use crate::seams::ResumeSeam;

/// One request for the tab's feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRequest {
    /// History the session bus decided to ask for.
    Feed(FeedRequest),
    /// A depth-capture command book capture decided.
    Book(BookCommand),
    /// Refill a reconnected feed from where the chart's tape ends.
    ResumeAfter(ResumeSeam),
    /// The trader pressed Reconnect or Reload: a source that stopped, or that
    /// is connected and quiet, may start again.
    Pressed,
}

/// A history request, phrased by the session and sent by the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedRequest {
    /// Venue candles covering this ask.
    Candles {
        /// The tab that asked, for the log.
        tab_id: u64,
        /// What is asked of the venue.
        ask: CandleAsk,
        /// Why, which decides what its delivery changes.
        purpose: CandlePurpose,
    },
    /// One page of older trades.
    OlderTrades {
        /// How many prints.
        count: usize,
    },
}

/// Why a candle request is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandlePurpose {
    /// The opening request, from the live edge.
    Opening,
    /// The minutes a daily base's seam leads lack.
    SeamMinutes,
    /// *Load older*: one more span behind the oldest candle held.
    Older {
        /// The oldest candle held when it was asked.
        oldest_ms: i64,
    },
}

/// What the feed's command channel did with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Queued.
    Sent,
    /// The channel was full: a busy frame, worth asking again.
    Busy,
    /// The channel is closed: the feed is gone and nothing will answer.
    Gone,
}

/// What the tab asks of the feed's depth pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookCommand {
    /// Start or stop capture from `initial_generation`.
    SetCapture {
        enabled: bool,
        initial_generation: u64,
    },
    /// Restart a running capture from `initial_generation`.
    Restart { initial_generation: u64 },
}
