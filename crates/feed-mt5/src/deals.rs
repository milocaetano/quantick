//! The venue's deal counter, turned from a stamp on every tick into the
//! sample series the engine's deal bars join prints against.
//!
//! MetaTrader folds several exchange deals into one tick and keeps no count
//! per tick; what it does keep is the session's running total
//! (`SYMBOL_SESSION_DEALS`). The bridge reads that total once per poll and
//! stamps it on every tick the poll fetched (`deals` in `PROTOCOL.md`). This
//! module reduces those stamps to one [`DealSample`] per *change* — the first
//! tick carrying a new reading, dated at the last tick the previous reading
//! covered — on the tape's own clock, so the engine can join a print to the
//! reading in force when it was read.
//!
//! One sample per change rather than per tick because the reading is a fact
//! about the poll, not the print: forty ticks fetched together carry the
//! same number forty times, and forty identical samples would only make the
//! series forty times heavier for a consumer that retains it all day.

use quantick_engine::DealSample;

use crate::protocol::Tick;

/// Reduces the per-tick `deals` stamps of one session to a sample series.
#[derive(Debug, Clone)]
pub struct DealSampler {
    /// `server_utc_offset_s × 1000`, the same correction the tick mapper
    /// applies, so a sample and the print it stamps share a clock.
    offset_ms: i64,
    /// The last reading turned into a sample; the dedupe.
    last: Option<u64>,
    /// A new reading, waiting for its round to end so it can be dated at
    /// the round's last tick — the last print the reading is known to
    /// cover, since the bridge reads the counter after it fetched the round.
    pending: Option<PendingReading>,
    /// How many ticks carried a stamp, and how many of those became samples.
    pub stats: DealSampleStats,
}

/// A reading first carried by a round whose end is not known yet.
#[derive(Debug, Clone, Copy)]
struct PendingReading {
    deals: u64,
    /// The round, by the send time every tick of it shares.
    round_sent_ms: i64,
    /// The newest tick of the round so far, on the bridge's clock.
    last_tick_ms: i64,
    /// The offset the round's ticks were mapped under. A heartbeat that
    /// restates the offset must not re-date a reading over ticks already
    /// sent under the old one.
    offset_ms: i64,
}

/// Counters for the health view: how the stamps reduced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DealSampleStats {
    /// Ticks that carried a `deals` stamp.
    pub stamped: u64,
    /// Stamps that changed the reading and became a sample.
    pub samples: u64,
    /// Stamps lower than the reading in force — a session rollover, or a
    /// terminal that answered out of order. Forwarded, never dropped: the
    /// engine decides what a lower reading means (see its deal builder).
    pub regressions: u64,
}

impl DealSampler {
    /// A sampler for a session whose ticks are stamped in server time
    /// `server_utc_offset_s` seconds ahead of UTC.
    #[must_use]
    pub fn new(server_utc_offset_s: i64) -> Self {
        Self {
            // Saturating for the same reason as the tick mapper: the offset is
            // declared by any process that dials the port.
            offset_ms: server_utc_offset_s.saturating_mul(1000),
            last: None,
            pending: None,
            stats: DealSampleStats::default(),
        }
    }

    /// The sample this tick contributes, if its stamp is a new reading.
    ///
    /// Ticks without a stamp — history pages, an older bridge — contribute
    /// nothing and are not counted as stamped.
    /// The sample this tick contributes, if a stamp became a new reading.
    ///
    /// Ticks without a stamp — history pages, an older bridge — contribute
    /// nothing and are not counted as stamped. A reading is dated at the
    /// last tick of the round that first carried it: the bridge reads the
    /// counter after it fetched the round, so the reading covers every tick
    /// of that round, and the engine — joining a print to the reading
    /// strictly before it — must see those prints under it, not credited
    /// again on top of a total that already holds them. The round's end is
    /// known when a tick of the next round arrives (ticks share `sent_ms`
    /// within a round), which is when the sample is emitted — ahead of that
    /// tick, as the stream sends it. A tick without `sent_ms` (an older
    /// bridge) has no round and is dated at its own time.
    pub fn observe(&mut self, tick: &Tick) -> Option<DealSample> {
        let deals = tick.deals?;
        self.stats.stamped += 1;
        let mut emitted = None;
        if let Some(pending) = self.pending {
            // A new stamp is a new round too: an in-process bridge can send
            // two rounds inside one millisecond, and keying on the send time
            // alone would fold the second reading into the first.
            if tick.sent_ms == Some(pending.round_sent_ms) && deals == pending.deals {
                self.pending = Some(PendingReading {
                    last_tick_ms: tick.time_ms,
                    ..pending
                });
            } else {
                self.pending = None;
                emitted = Some(self.emit(pending.deals, pending.last_tick_ms, pending.offset_ms));
            }
        }
        if self.pending.is_none() && self.last != Some(deals) {
            match tick.sent_ms {
                Some(round_sent_ms) => {
                    self.pending = Some(PendingReading {
                        deals,
                        round_sent_ms,
                        last_tick_ms: tick.time_ms,
                        offset_ms: self.offset_ms,
                    });
                }
                None => emitted = Some(self.emit(deals, tick.time_ms, self.offset_ms)),
            }
        }
        emitted
    }

    /// The reading still waiting for its round to end, emitted now — on a
    /// heartbeat, which means no tick has come for a second, so the round
    /// is over. Without this the last reading of a connection would wait
    /// for a next round that never comes.
    pub fn finish(&mut self) -> Option<DealSample> {
        let pending = self.pending.take()?;
        Some(self.emit(pending.deals, pending.last_tick_ms, pending.offset_ms))
    }

    /// Turn a reading into the sample the engine joins prints against, on
    /// the clock its ticks were mapped under.
    fn emit(&mut self, deals: u64, taken_ms: i64, offset_ms: i64) -> DealSample {
        if self.last.is_some_and(|last| deals < last) {
            self.stats.regressions += 1;
        }
        self.last = Some(deals);
        self.stats.samples += 1;
        DealSample {
            time_ms: taken_ms.saturating_sub(offset_ms),
            session_deals: deals,
        }
    }

    /// The reading in force after the last stamped tick, if any.
    #[must_use]
    pub fn reading(&self) -> Option<u64> {
        self.last
    }

    /// Follow the bridge's clock as the tick mapper does: a heartbeat may
    /// restate the server offset, and a sample and the print it stamps must
    /// keep sharing one clock or the join lands them hours apart.
    pub fn set_server_utc_offset_s(&mut self, offset_s: i64) {
        self.offset_ms = offset_s.saturating_mul(1000);
    }
}

#[cfg(test)]
#[path = "deals_tests.rs"]
mod deals_tests;
