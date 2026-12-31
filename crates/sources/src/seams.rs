//! The seams in one chart's tape: where a resumed session may overlap what the
//! chart already holds, and which stretches of market time no print covers.
//!
//! [`TimelineSeams`] is the single owner of both decisions. A reconnect that
//! keeps the timeline [`arm`](TimelineSeams::arm)s a resume floor; the first
//! event of the new session goes through [`resume`](TimelineSeams::resume),
//! which drops the replayed overlap and marks the silence before the first
//! fresh print. Source-sequence gaps arrive already measured and go through
//! [`retain`](TimelineSeams::retain). The host only routes events here and
//! ingests what comes back; it never edits the floor or the gap list itself.

use quantick_engine::Trade;

use crate::feed_event::{FeedGap, MAX_REMEMBERED_GAPS, MIN_MARKED_GAP_MS, past_resume_floor};
use crate::history_reach::Outage;

/// The resume floor and the remembered gaps of one chart's timeline.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimelineSeams {
    /// After a reconnect that kept the timeline, the market time the chart had
    /// already reached. Every print at or before it belongs to the window the
    /// new session replays. `None` on a session that started from an empty
    /// chart, which has nothing to overlap with.
    floor: Option<i64>,
    /// Silences no print covers, in market time, oldest first and bounded by
    /// [`MAX_REMEMBERED_GAPS`].
    gaps: Vec<FeedGap>,
    /// Once the oldest gaps fell off the bounded list, the market time from
    /// which the list is whole again: before it, a stretch may have lost
    /// data no gap still says.
    whole_from_ms: Option<i64>,
    /// A silence asked for by `QUANTICK_FEED_GAP`, still waiting for bars to
    /// land between. Cleared once landed, so the hook marks one gap.
    pending_demo_ms: Option<i64>,
}

impl TimelineSeams {
    /// Seams with no floor and no gaps, carrying the demo silence a scripted
    /// run asked for, if any.
    #[must_use]
    pub fn with_demo(demo_ms: Option<i64>) -> Self {
        Self {
            pending_demo_ms: demo_ms,
            ..Self::default()
        }
    }

    /// Arm the resume floor at the market time the chart had reached; `None`
    /// (an empty chart) leaves nothing to resume onto.
    pub fn arm(&mut self, floor_ms: Option<i64>) {
        self.floor = floor_ms;
    }

    /// Drop the floor: a rebuild has no timeline to resume onto, and a feed
    /// that refills the hole owns the seam itself.
    pub fn disarm(&mut self) {
        self.floor = None;
    }

    /// Whether the next batch belongs to a resumed session.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.floor.is_some()
    }

    /// The armed resume floor, if any.
    #[must_use]
    pub fn floor(&self) -> Option<i64> {
        self.floor
    }

    /// Forget the timeline: its floor and its gaps. A pending demo silence is
    /// a request about the run, not the timeline, and stays.
    pub fn forget(&mut self) {
        self.floor = None;
        self.gaps.clear();
        self.whole_from_ms = None;
    }

    /// The prints in `batch` the chart has not already seen, taking the floor.
    ///
    /// The floor lives for exactly one event that holds prints: an empty one
    /// replayed nothing, so the floor waits and the hole is still judged.
    /// A session replays its window once, at the start; leaving the floor up
    /// past that swallowed the next *load older* answer whole (every older
    /// print is below the floor), and on a venue that replays nothing it
    /// waited for the next natural print and called the quiet in between a
    /// gap. The silence from the floor to the first fresh print is marked
    /// through [`Self::mark_silence`].
    ///
    /// Empty when unarmed or when nothing in `batch` is fresh.
    pub fn resume<'t>(&mut self, batch: &'t [Trade], feed: &str, symbol: &str) -> &'t [Trade] {
        if batch.is_empty() {
            return &[];
        }
        let Some(floor_ms) = self.floor.take() else {
            return &[];
        };
        let fresh = past_resume_floor_logged(batch, floor_ms, feed, symbol);
        if let Some(first) = fresh.first() {
            self.mark_silence(floor_ms, first.timestamp_ms, feed, symbol);
        }
        fresh
    }

    /// Mark the silence between `from_ms` and `to_ms` when it is long enough
    /// to be worth marking, returning the gap it marked.
    ///
    /// Short silences are the recovery path working, and marking them would
    /// be noise that teaches the trader to stop reading marks; see
    /// [`MIN_MARKED_GAP_MS`].
    pub fn mark_silence(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        feed: &str,
        symbol: &str,
    ) -> Option<FeedGap> {
        let gap = FeedGap { from_ms, to_ms };
        if gap.duration_ms() < MIN_MARKED_GAP_MS {
            return None;
        }
        self.retain(gap, feed, symbol);
        Some(gap)
    }

    /// Keep `gap` with no duration threshold: confirmed source loss counts
    /// even when equal timestamps bracket the missing messages. Bounded, and
    /// the newest gaps are the ones on screen, so the oldest falls off.
    pub fn retain(&mut self, gap: FeedGap, feed: &str, symbol: &str) {
        if self.gaps.len() >= MAX_REMEMBERED_GAPS {
            let dropped = self.gaps.remove(0);
            self.whole_from_ms = self.whole_from_ms.max(Some(dropped.to_ms));
        }
        self.gaps.push(gap);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_GAP_MARKED",
            feed = %feed,
            symbol = %symbol,
            from_ms = gap.from_ms,
            to_ms = gap.to_ms,
            duration_ms = gap.duration_ms(),
            "marked a stretch of market time no print covers"
        );
    }

    /// Land the demo silence once the chart has `bar_count` bars to sit
    /// between, ending it at the open of the middle bar (`open_at(index)`),
    /// so the seam is on screen at the zoom a capture opens on. It goes
    /// through [`Self::mark_silence`], so a hooked run and a real reconnect
    /// draw the same mark from the same list.
    pub fn land_demo(
        &mut self,
        bar_count: usize,
        open_at: impl Fn(usize) -> i64,
        feed: &str,
        symbol: &str,
    ) {
        let Some(silence_ms) = self.pending_demo_ms else {
            return;
        };
        // A seam is a boundary, and a boundary needs a bar on each side.
        if bar_count < 2 {
            return;
        }
        let to_ms = open_at(bar_count / 2);
        self.pending_demo_ms = None;
        self.mark_silence(to_ms - silence_ms, to_ms, feed, symbol);
    }

    /// Where the remembered gaps are whole from, once older ones fell off;
    /// `None` while every gap is remembered.
    #[must_use]
    pub fn whole_from_ms(&self) -> Option<i64> {
        self.whole_from_ms
    }

    /// The remembered gaps, oldest first.
    #[must_use]
    pub fn gaps(&self) -> &[FeedGap] {
        &self.gaps
    }

    /// The remembered gaps as a history run reads them.
    #[must_use]
    pub fn outages(&self) -> Vec<Outage> {
        self.gaps.iter().map(|gap| gap.outage()).collect()
    }
}

/// [`past_resume_floor`] for `feed`'s `symbol`, with what it drops logged
/// rather than silent, like the same rule inside `quantick-feed-mt5`: a print
/// that was dropped is a print the chart chose not to count, and that choice
/// is reviewable.
fn past_resume_floor_logged<'a>(
    batch: &'a [Trade],
    floor_ms: i64,
    feed: &str,
    symbol: &str,
) -> &'a [Trade] {
    let fresh = past_resume_floor(batch, floor_ms);
    let dropped = batch.len() - fresh.len();
    if dropped > 0 {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_RESUME_OVERLAP_DROPPED",
            feed = %feed,
            symbol = %symbol,
            dropped,
            floor_ms,
            "dropped the window a resumed session replayed"
        );
    }
    fresh
}

/// Where a chart's tape ends, exactly enough to resume a source onto it.
///
/// MT5 prints share milliseconds and carry no stable id across sessions, so
/// time alone cannot say which prints at the last millisecond the chart
/// already holds. The count can: a refill that re-delivers that millisecond
/// skips exactly the first `held_at_last` of its prints there and keeps the
/// rest, which is what one continuous load would have charted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumeSeam {
    /// The newest print held, UTC ms.
    pub last_ms: i64,
    /// How many held prints share `last_ms`.
    pub held_at_last: usize,
    /// The id of the newest print held, under the rule of
    /// [`oldest_id`](Self::oldest_id).
    pub last_id: Option<u64>,
    /// The oldest print held, UTC ms: where a *load older* pages from.
    pub oldest_ms: i64,
    /// Its id, for a venue whose ids last across sessions (Binance) to page
    /// from; `None` when the feed that built the seam numbers its own prints.
    pub oldest_id: Option<u64>,
}

impl ResumeSeam {
    /// The seam of a held tape, or `None` for an empty one.
    #[must_use]
    pub fn of_tape(tape: &quantick_engine::trade_tape::TradeTape) -> Option<Self> {
        let newest = tape.last()?;
        let last_ms = newest.timestamp_ms;
        let held_at_last = tape
            .iter()
            .rev()
            .take_while(|trade| trade.timestamp_ms == last_ms)
            .count();
        let oldest = tape.first()?;
        Some(Self {
            last_ms,
            held_at_last,
            last_id: Some(newest.agg_id),
            oldest_ms: oldest.timestamp_ms,
            oldest_id: Some(oldest.agg_id),
        })
    }

    /// The same seam with `oldest` as the oldest print held: older pages the
    /// chart accepted and has not put on its tape yet are held too, and must
    /// not be asked for again.
    #[must_use]
    pub fn reaching_back_to(self, oldest: &Trade) -> Self {
        Self {
            oldest_ms: oldest.timestamp_ms,
            oldest_id: Some(oldest.agg_id),
            ..self
        }
    }
}

#[cfg(test)]
#[path = "seams_tests.rs"]
mod tests;
