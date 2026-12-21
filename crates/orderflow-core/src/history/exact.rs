//! The exact level log: every total each base bucket held, beside the display
//! runs that absorb churn under 10%.
//!
//! Contract: a record here is a [`LiquidityRun`] whose quantity is the bucket's
//! true total, and it ends at every update that changes that total, so a
//! bucket's consecutive records are the true before and after of the update.
//! Updates sharing one millisecond fold into the last total of that instant:
//! the instant is the finest time a reduction is keyed by. Closed records are
//! kept in market order (end, then key within one update). Retention bounds the
//! log with the display runs; the run count cap and the log's share of the
//! byte cap (`CaptureConfig::history_byte_split`) bound it on their own, and
//! [`ExactLog::evicted_through_ms`] tells a read where that left it
//! incomplete. Nothing here changes the display runs.

use super::*;

/// See the module contract.
#[derive(Debug, Clone, Default)]
pub(super) struct ExactLog {
    /// Closed records, in end order.
    pub(super) archived: VecDeque<LiquidityRun>,
    /// One open record per non-empty bucket of the current book.
    pub(super) active: BTreeMap<LevelKey, LiquidityRun>,
    /// The latest end among the records retention or a cap has evicted.
    evicted_through_ms: Option<i64>,
}

impl ExactLog {
    /// Open the record of a bucket a snapshot installed.
    pub(super) fn open(&mut self, key: LevelKey, run: LiquidityRun) {
        self.active.insert(key, run);
    }

    /// Record the bucket at `key` holding `current` after an update at
    /// `timestamp_ms`; `left_view` when an emptied bucket slid off the view.
    pub(super) fn observe(
        &mut self,
        key: LevelKey,
        current: Option<(Decimal, Decimal)>,
        timestamp_ms: i64,
        generation: u64,
        left_view: bool,
    ) {
        match (self.active.get_mut(&key), current) {
            (Some(run), Some((_, quantity))) if run.quantity == quantity => {}
            // A second update in the instant the record opened: only the
            // instant's last total is observable.
            (Some(run), Some((_, quantity)))
                if run.start_ms == timestamp_ms && run.generation == generation =>
            {
                run.quantity = quantity;
            }
            // Mutated in place, so a changed total allocates nothing but its
            // closed copy's slot.
            (Some(run), Some((_, quantity))) => {
                let mut closed = run.clone();
                closed.end_ms = Some(timestamp_ms);
                run.quantity = quantity;
                run.start_ms = timestamp_ms;
                run.generation = generation;
                self.archived.push_back(closed);
            }
            (Some(_), None) => {
                if let Some(mut run) = self.active.remove(&key) {
                    run.end_ms = Some(timestamp_ms);
                    run.left_view = left_view;
                    self.archived.push_back(run);
                }
            }
            (None, Some((bucket, quantity))) => {
                self.active.insert(
                    (key.0, bucket),
                    LiquidityRun {
                        generation,
                        side: key.0.public(),
                        price_bucket: bucket,
                        quantity,
                        start_ms: timestamp_ms,
                        end_ms: None,
                        left_view: false,
                    },
                );
            }
            (None, None) => {}
        }
    }

    /// Close every open record at a gap.
    pub(super) fn close_all(&mut self, timestamp_ms: i64) {
        for (_, mut run) in std::mem::take(&mut self.active) {
            run.end_ms = Some(timestamp_ms);
            self.archived.push_back(run);
        }
    }

    /// Evict the records that ended at or before `cutoff`. Open records keep
    /// their start: a read clips them to its window.
    pub(super) fn truncate_before(&mut self, cutoff: i64) {
        while self
            .archived
            .front()
            .and_then(|run| run.end_ms)
            .is_some_and(|end| end <= cutoff)
        {
            self.pop_front();
        }
    }

    /// Evict the oldest records until the log holds at most `max_runs`
    /// closed records and `max_bytes` of them.
    pub(super) fn cap(&mut self, max_runs: usize, max_bytes: usize) {
        while self.archived.len() > max_runs || self.bytes() > max_bytes {
            if !self.pop_front() {
                break;
            }
        }
    }

    fn pop_front(&mut self) -> bool {
        let Some(run) = self.archived.pop_front() else {
            return false;
        };
        self.evicted_through_ms = self.evicted_through_ms.max(run.end_ms);
        true
    }

    /// Approximate bytes of the closed records, the part the caps bound.
    pub(super) fn bytes(&self) -> usize {
        self.archived.len() * size_of::<LiquidityRun>()
    }

    /// The latest end among the evicted records: an update at or before it
    /// may have lost its before.
    pub(super) fn evicted_through_ms(&self) -> Option<i64> {
        self.evicted_through_ms
    }

    pub(super) fn clear(&mut self) {
        self.archived.clear();
        self.active.clear();
    }
}

#[cfg(test)]
#[path = "exact_tests.rs"]
mod exact_tests;
