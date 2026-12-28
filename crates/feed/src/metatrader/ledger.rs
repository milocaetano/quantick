//! What the MetaTrader feed remembers across bridge sessions, as pure state.
//!
//! The listener hands the feed a stream of [`Mt5Event`]s; the feed forwards
//! trades to the chart under three rules the module docs state (reconnect
//! overlap dropped, opening block prepended only into an empty chart, every
//! *load older* answered exactly once). Those rules are decisions over a
//! handful of cursors, and they live here, where each transition is a method
//! that takes the event's data and returns what to forward — no channel, no
//! clock, no log. The driver in `metatrader/mod.rs` does the sending and logging.
//!
//! [`Mt5Event`]: quantick_feed_mt5::Mt5Event

use quantick_engine::Trade;

use super::OhlcvBlock;
use quantick_sources::feed_event::FeedContinuity;
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OHLCV_DAILY_INTERVAL_MS};
use quantick_sources::seams::ResumeSeam;

/// The earlier of two optional timestamps, treating `None` as "no opinion".
///
/// Not `Option::min`: that orders `None` *below* every `Some`, so folding a
/// fresh batch into an empty cursor with it yields `None` — a chart that just
/// drew its opening block would go on reporting it holds nothing, and every
/// "load older" would be refused as "nothing charted yet".
pub(super) fn earlier(current: Option<i64>, candidate: Option<i64>) -> Option<i64> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (held, None) => held,
        (None, fresh) => fresh,
    }
}

/// The trade cursors the forwarding rules are decided against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TapeLedger {
    /// Whether any trade reached the UI yet: the first non-empty history block
    /// may be prepended only into an empty chart.
    forwarded_any: bool,
    /// Whether the bridge has re-sent an opening block, which only a reconnect
    /// does. Set where the reconnect is already detected, never on the first
    /// block: setting it there made the session's *own* slices look like a
    /// repeat and dropped every one of them.
    opening_block_resent: bool,
    /// Newest trade timestamp forwarded to the UI. Reconnect history overlaps
    /// what was already streamed live; only strictly-newer trades pass.
    last_forwarded_ms: i64,
    /// How many forwarded trades share `last_forwarded_ms`: the other half of
    /// the seam a refill deduplicates against (see [`ResumeSeam`]).
    at_last: usize,
    /// Where a lost session left the tape, owed as a continuity gap to the
    /// first trade forwarded after it.
    pending_gap: Option<i64>,
    /// Oldest trade timestamp forwarded to the UI: the floor a page's overlap
    /// is trimmed against.
    ///
    /// Tracked here rather than asked of the chart because this is the only
    /// place that sees every trade *before* the UI decides what to keep: a tab
    /// that trimmed its retained window would otherwise page from the trim
    /// point and re-fetch what it just dropped, forever. `None` until
    /// something has been forwarded — there is no "older than nothing".
    oldest_forwarded_ms: Option<i64>,
    /// Where the *next* page is asked from — deliberately not the same number.
    ///
    /// A page can move the search hours and yield no trades at all: a pre-open
    /// stretch is thousands of quote-only ticks that map to nothing, and a
    /// window over a closed market holds none to begin with. Paging from the
    /// oldest *trade* would re-request that identical window on every click
    /// and the trader could never get past it. So this follows whichever is
    /// older, the oldest trade in hand or how far the bridge said it searched.
    paging_floor_ms: Option<i64>,
    /// Whether a request is outstanding with no reply yet.
    ///
    /// The chart counts loads: `Tab::request_older_history` begins one for
    /// every command it queues, and only a `HistoryPrepended` ends one. So
    /// every command must be answered exactly once, including the ones no
    /// bridge will ever serve — a session that died holding one, a listener
    /// that never came back. This flag is what lets those be answered here.
    page_outstanding: bool,
    /// Where a resumed session's live tape may still replay prints the chart
    /// holds; `None` once a print past it went through.
    live_seam: Option<LiveSeam>,
}

/// The part of a [`ResumeSeam`] a resumed session's live tape has not yet
/// walked past.
///
/// A bridge resumes its live pump from the end of its reconnect block. When
/// that block stops short of the chart — MetaTrader truncates a range answer
/// without saying so — the pump re-sends, as live, prints the chart already
/// holds. They are the same venue prints, so dropping them is deduplication,
/// not repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveSeam {
    last_ms: i64,
    /// Prints at `last_ms` the chart holds and this session has not yet sent.
    skip_at_last: usize,
    /// Replayed prints dropped so far, said once when the seam is passed.
    dropped: usize,
}

impl LiveSeam {
    /// The live seam after a reconnect block, or `None` when the block
    /// already carried the session past the chart's last print.
    fn after_block(seam: ResumeSeam, block: &[Trade]) -> Option<Self> {
        if block.iter().any(|t| t.timestamp_ms > seam.last_ms) {
            return None;
        }
        let sent_at_last = block
            .iter()
            .filter(|t| t.timestamp_ms == seam.last_ms)
            .count();
        Some(Self {
            last_ms: seam.last_ms,
            skip_at_last: seam.held_at_last.saturating_sub(sent_at_last),
            dropped: 0,
        })
    }
}

/// What the live seam made of one live print.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum LivePrint {
    /// The chart already holds it.
    Held,
    /// New. `replayed` is the run dropped before it, when it is the print
    /// that closed a seam that dropped any.
    New { replayed: Option<LiveReplay> },
}

/// The replayed run a live seam dropped, reported once.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LiveReplay {
    pub(super) dropped: usize,
    pub(super) last_ms: i64,
}

/// What became of one history block the bridge pushed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum HistoryBlock {
    /// Nothing in it; nothing to do.
    Empty,
    /// The chart's first trades: prepend them whole.
    Opening(Vec<Trade>),
    /// Reconnect history over a chart that already holds trades: the block
    /// opens a refill of the hole between `seam` and it.
    Resumed { block: Vec<Trade>, seam: ResumeSeam },
}

/// What became of one slice of the opening session.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpeningSlice {
    /// A reconnect re-ran the opening block over a session the chart already
    /// holds; the slice is refused whole.
    AlreadyHeld { count: usize },
    /// Prepend the trades strictly older than the chart's oldest.
    Prepend {
        older: Vec<Trade>,
        overlap_dropped: usize,
    },
}

/// A page (or slice) trimmed to what is strictly older than the chart holds.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Trimmed {
    pub(super) older: Vec<Trade>,
    pub(super) overlap_dropped: usize,
}

impl Default for TapeLedger {
    fn default() -> Self {
        Self {
            forwarded_any: false,
            opening_block_resent: false,
            last_forwarded_ms: i64::MIN,
            at_last: 0,
            pending_gap: None,
            oldest_forwarded_ms: None,
            paging_floor_ms: None,
            page_outstanding: false,
            live_seam: None,
        }
    }
}

impl TapeLedger {
    /// Where the next *load older* is asked from; `None` while nothing is
    /// charted.
    pub(super) fn paging_floor_ms(&self) -> Option<i64> {
        self.paging_floor_ms
    }

    /// A trade is about to go out as live. Returns the continuity gap a lost
    /// session left owed, which goes out first.
    pub(super) fn forward(&mut self, trade: &Trade) -> Option<FeedContinuity> {
        self.forwarded_any = true;
        if trade.timestamp_ms > self.last_forwarded_ms {
            self.last_forwarded_ms = trade.timestamp_ms;
            self.at_last = 1;
        } else if trade.timestamp_ms == self.last_forwarded_ms {
            self.at_last += 1;
        }
        // A live print sets the floor only on a chart that has none: after
        // that the oldest trade is behind, not ahead, and `min` keeps it there.
        self.oldest_forwarded_ms = earlier(self.oldest_forwarded_ms, Some(trade.timestamp_ms));
        self.paging_floor_ms = earlier(self.paging_floor_ms, self.oldest_forwarded_ms);
        crate::continuity::mt5_reconnect_gap(trade, &mut self.pending_gap)
    }

    /// Whether a live print is one the chart already holds: before the live
    /// seam, or one of the prints at its millisecond the chart has. The
    /// first print past it disarms the seam for the rest of the session.
    pub(super) fn screen_live(&mut self, trade: &Trade) -> LivePrint {
        let Some(seam) = self.live_seam.as_mut() else {
            return LivePrint::New { replayed: None };
        };
        match trade.timestamp_ms.cmp(&seam.last_ms) {
            std::cmp::Ordering::Less => {}
            std::cmp::Ordering::Equal if seam.skip_at_last > 0 => seam.skip_at_last -= 1,
            _ => {
                let replayed = (seam.dropped > 0).then_some(LiveReplay {
                    dropped: seam.dropped,
                    last_ms: seam.last_ms,
                });
                self.live_seam = None;
                return LivePrint::New { replayed };
            }
        }
        seam.dropped += 1;
        LivePrint::Held
    }

    /// The bridge pushed its recent-history block.
    pub(super) fn history_block(&mut self, batch: Vec<Trade>) -> HistoryBlock {
        if batch.is_empty() {
            return HistoryBlock::Empty;
        }
        if self.forwarded_any {
            // Reconnect history. The refill this opens owns the hole, and
            // with it the decision whether a gap is marked; the opening
            // slices it does not claim cover a session the chart already
            // holds, so they are refused from now on.
            self.opening_block_resent = true;
            self.pending_gap = None;
            let seam = self.seam();
            self.live_seam = LiveSeam::after_block(seam, &batch);
            return HistoryBlock::Resumed { block: batch, seam };
        }
        self.forwarded_any = true;
        self.last_forwarded_ms = batch
            .iter()
            .map(|t| t.timestamp_ms)
            .max()
            .unwrap_or(self.last_forwarded_ms);
        self.at_last = batch
            .iter()
            .filter(|t| t.timestamp_ms == self.last_forwarded_ms)
            .count();
        self.oldest_forwarded_ms = earlier(
            self.oldest_forwarded_ms,
            batch.iter().map(|t| t.timestamp_ms).min(),
        );
        self.paging_floor_ms = earlier(self.paging_floor_ms, self.oldest_forwarded_ms);
        HistoryBlock::Opening(batch)
    }

    /// One slice of the opening session arrived behind the chart's first.
    ///
    /// Nobody asked for it, so `page_outstanding` is deliberately left alone:
    /// a trader who pressed *+ older* while the morning was still filling in
    /// is still owed the answer to *that*.
    pub(super) fn opening_slice(&mut self, trades: Vec<Trade>) -> OpeningSlice {
        if self.opening_block_resent {
            return OpeningSlice::AlreadyHeld {
                count: trades.len(),
            };
        }
        let Trimmed {
            older,
            overlap_dropped,
        } = self.trim_older(trades);
        // The next *+ older* press starts below the whole opening block, not
        // below the slice the chart first painted — otherwise the first press
        // would re-fetch the morning that just arrived.
        self.paging_floor_ms = earlier(self.paging_floor_ms, self.oldest_forwarded_ms);
        OpeningSlice::Prepend {
            older,
            overlap_dropped,
        }
    }

    /// The reply a *load older* was owed.
    pub(super) fn history_page(
        &mut self,
        trades: Vec<Trade>,
        scanned_to_utc_ms: Option<i64>,
    ) -> Trimmed {
        // Cleared before anything can fail, so no later exit leaves the flag
        // set on a task that is ending.
        self.page_outstanding = false;
        let trimmed = self.trim_older(trades);
        // The search cursor follows the *search*, so a page that crossed hours
        // of quote-only ticks and mapped none of them still moves the next
        // click past them. A bridge that reports nothing leaves this on the
        // trades, which is the old behaviour and no worse than it.
        self.paging_floor_ms = earlier(
            earlier(self.paging_floor_ms, self.oldest_forwarded_ms),
            scanned_to_utc_ms,
        );
        trimmed
    }

    /// Where the forwarded tape ends, for a refill to start from.
    pub(super) fn seam(&self) -> ResumeSeam {
        ResumeSeam {
            last_ms: self.last_forwarded_ms,
            held_at_last: self.at_last,
            oldest_ms: self.oldest_forwarded_ms.unwrap_or(self.last_forwarded_ms),
            oldest_id: None,
            last_id: None,
        }
    }

    /// A fresh feed took over a chart that already holds `seam`: behave as
    /// the feed that forwarded it would, so the bridge's first block is read
    /// as reconnect history rather than prepended over the chart. A feed
    /// that already forwarded something keeps its own, truer seam.
    pub(super) fn seed(&mut self, seam: ResumeSeam) {
        if self.forwarded_any {
            return;
        }
        self.forwarded_any = true;
        self.last_forwarded_ms = seam.last_ms;
        self.at_last = seam.held_at_last;
        self.oldest_forwarded_ms = Some(seam.oldest_ms);
        self.paging_floor_ms = Some(seam.oldest_ms);
        // A session whose block brings nothing goes straight to live.
        self.live_seam = LiveSeam::after_block(seam, &[]);
    }

    /// A *load older* went on the wire; its reply is now owed.
    pub(super) fn page_asked(&mut self) {
        self.page_outstanding = true;
    }

    /// Whether the chart's *load older* is still owed its reply. Replies
    /// carry no request id, so nobody else may ask until it lands.
    pub(super) fn page_owed(&self) -> bool {
        self.page_outstanding
    }

    /// The bridge session was lost. Arms the continuity gap when anything was
    /// forwarded, and returns whether a page request died with the session
    /// and must be answered empty here.
    pub(super) fn session_lost(&mut self) -> bool {
        if self.forwarded_any {
            self.pending_gap = Some(self.last_forwarded_ms);
        }
        std::mem::take(&mut self.page_outstanding)
    }

    /// The listener ended. Returns whether a page request is still owed an
    /// answer nobody downstream will give.
    pub(super) fn listener_ended(&mut self) -> bool {
        std::mem::take(&mut self.page_outstanding)
    }

    /// Keep only trades strictly older than the chart's oldest. The bridge
    /// answers on whole-second boundaries (`copy_ticks_range` takes no finer
    /// unit), so a page can carry the far side of the cursor's own
    /// millisecond — prepending those would draw prints twice.
    fn trim_older(&mut self, trades: Vec<Trade>) -> Trimmed {
        let served = trades.len();
        let floor = self.oldest_forwarded_ms.unwrap_or(i64::MAX);
        let older: Vec<_> = trades
            .into_iter()
            .filter(|t| t.timestamp_ms < floor)
            .collect();
        self.oldest_forwarded_ms = earlier(
            self.oldest_forwarded_ms,
            older.iter().map(|t| t.timestamp_ms).min(),
        );
        Trimmed {
            overlap_dropped: served - older.len(),
            older,
        }
    }
}

/// The candle block a bridge pushed, held for whoever asks later.
///
/// Every other provider fetches candles when the pane requests them. Nothing
/// on MetaTrader answers that: the back-channel carries one message and it is
/// for ticks, the Expert Advisor never reads its socket at all, and no bridge
/// implements a candle request — so the block arrives when the bridge decides
/// and simply does. Holding it here is what lets this provider answer the same
/// `FetchOhlcv` as the others: the request does not reach a venue, it reads
/// what already arrived.
///
/// One block per interval: a bridge pushes its M1 block and, when it serves
/// them, a D1 block beside it, and each replaces only its own predecessor.
#[derive(Default)]
pub(super) struct CandleShelf {
    blocks: std::collections::BTreeMap<i64, OhlcvBlock>,
    /// How many times the candle answer has changed. The boolean capability
    /// is a latch — it rises with the first block and cannot fall — so an
    /// empty first block would otherwise be the last word: a consumer that
    /// cached that emptiness would never see another edge, and the full block
    /// from the next routine reconnect would be held forever behind a pane
    /// that stopped asking. Every block that changes the answer to a request
    /// for minutes moves this, including a replacement.
    generation: u64,
    /// The same counter for the answer to a request for days. Two counters,
    /// not one: a daily block landing must not tell a chart folding minutes
    /// that its base went stale.
    daily_generation: u64,
}

impl CandleShelf {
    /// The finest block held, if any — whether candles are on hand at all.
    pub(super) fn block(&self) -> Option<&OhlcvBlock> {
        self.blocks.values().next()
    }

    /// The block at `interval_ms`, or the finest one held when there is no
    /// usable one at that interval. An empty block at the interval asked for
    /// counts as none: a bridge whose terminal had no D1 history pushes an
    /// empty daily block, and answering with it would hide the minutes the
    /// chart can fold days from.
    pub(super) fn block_for(&self, interval_ms: i64) -> Option<&OhlcvBlock> {
        self.blocks
            .get(&interval_ms)
            .filter(|block| !block.bars.is_empty())
            .or_else(|| self.block())
    }

    /// The generation of the answer to a request for minutes.
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// The generation of the answer to a request for days.
    pub(super) fn daily_generation(&self) -> u64 {
        self.daily_generation
    }

    /// Hold a new block, replacing any earlier one at its interval, and move
    /// the generation of every request whose answer it changed — only those.
    /// A daily block landing leaves the minute answer as it was, so a chart
    /// folding minutes keeps its base; minutes landing while no usable daily
    /// block is held change the daily answer too, since they stand in for it.
    pub(super) fn store(&mut self, block: OhlcvBlock) {
        let answers = |shelf: &Self| {
            [OHLCV_BASE_INTERVAL_MS, OHLCV_DAILY_INTERVAL_MS]
                .map(|asked| shelf.block_for(asked).map(|held| held.interval_ms))
        };
        let before = answers(self);
        let stored = block.interval_ms;
        self.blocks.insert(stored, block);
        let after = answers(self);
        let changed = |index: usize| after[index] != before[index] || after[index] == Some(stored);
        if changed(0) {
            self.generation = self.generation.saturating_add(1);
        }
        if changed(1) {
            self.daily_generation = self.daily_generation.saturating_add(1);
        }
    }
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod ledger_tests;
