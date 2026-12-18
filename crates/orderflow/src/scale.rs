//! The session-wide bubble size scales, maintained one print at a time.
//!
//! [`SessionScale`] sizes a *print* (clusters at capture resolution); [`SummaryScale`]
//! sizes a *pie* (a closed bar's flow at one price range, against the busiest minute).
//! Both are viewport-free (native buckets, no display grouping, no resync split), never
//! forget (retention trims what is drawn, not what a quantity means) and are deterministic
//! (integer time math, `Decimal` quantities, `BTreeMap`). A mark the viewport merges past
//! its scale simply saturates at the maximum radius.
//!
//! Each scale also keeps the reference in force over time ([`ReferenceLog`]): a
//! mark reads the reference in force when it began, so later prints never resize
//! a bubble already drawn (#1869).

use std::collections::BTreeMap;
use std::mem::size_of;

use quantick_engine::Side;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::in_force::InForce;

/// Tape time behind one summary-scale total, per price bucket.
///
/// Fixed, not the bar duration: the full-size pie must mean the same quantity
/// whatever bars the chart is cut into. One minute is the order of magnitude of the
/// bars a summary is read on, so a typical pie lands mid-scale.
pub const SUMMARY_WINDOW_MS: i64 = 60_000;

/// How far a measured reference must leave the one in force, as a ratio
/// (three sixteenths of an octave, about 14%), to replace it: under it the
/// tape is only breathing, and a reference that moved with every print made
/// every bubble on screen shimmer.
const REFERENCE_HYSTERESIS: f64 = 1.138_788_634_756_691_6; // 2^(3/16)

/// Entries a scale holds before its references are logged: under it the
/// session has barely begun, a P99 is only the largest few, and pinning a
/// bubble to it would peg the session's first marks at full size. Until then a
/// mark reads the live value.
const REFERENCE_WARM_UP: u64 = 100;

/// Updates between two reference measurements. The P99 walk costs about a
/// microsecond on a long session; measuring every 32nd update keeps ingest
/// cheap, and a reference 32 prints late is well inside the hysteresis.
const REFERENCE_EVERY: u64 = 32;

/// The reference in force over time: a step function of print time, extended
/// only at its newest end, so the reference of a past instant never changes.
/// Also the native tape's drawn full size
/// ([`TapeDotMemory`](crate::projection::TapeDotMemory)).
#[derive(Debug, Clone, Default)]
pub(crate) struct ReferenceLog {
    /// Each reference and the instant it came into force, oldest first.
    steps: InForce<(i64, Decimal)>,
}

impl ReferenceLog {
    /// Put `measured` in force from `from_ms` when it left the reference in
    /// force by [`REFERENCE_HYSTERESIS`]; never at or before the newest step.
    pub(crate) fn observe(&mut self, from_ms: i64, measured: Decimal) {
        if measured <= Decimal::ZERO {
            return;
        }
        // A logged step is never rewritten.
        let from_ms = self.steps.last().map_or(from_ms, |&(last_ms, _)| {
            from_ms.max(last_ms.saturating_add(1))
        });
        self.steps.observe((from_ms, measured), |&(_, held)| {
            let ratio = measured.to_f64().unwrap_or(0.0) / held.to_f64().unwrap_or(1.0);
            ratio >= REFERENCE_HYSTERESIS || ratio <= REFERENCE_HYSTERESIS.recip()
        });
    }

    /// The reference in force at `time_ms`; before the first step, the first;
    /// `None` while nothing was logged.
    pub(crate) fn at(&self, time_ms: i64) -> Option<Decimal> {
        self.steps.at_or_first(time_ms).map(|step| step.1)
    }

    /// Forget the steps that ended at or before `cutoff_ms`.
    pub(crate) fn prune(&mut self, cutoff_ms: i64) {
        self.steps.prune(cutoff_ms);
    }

    fn approximate_bytes(&self) -> usize {
        self.steps.approximate_bytes()
    }
}

/// One open cluster: anchored at its first print, still accepting joins.
#[derive(Debug, Clone, Copy)]
struct OpenCluster {
    anchor_ms: i64,
    quantity: Decimal,
}

/// One open per-bucket summary window: totals prints until the minute turns.
#[derive(Debug, Clone, Copy)]
struct OpenWindow {
    window_index: i64,
    quantity: Decimal,
}

/// Accumulated multiset of quantities with rank queries.
///
/// The shared core of both scales: entries only ever grow in count (the
/// ratchet), an *open* aggregate is counted at its current sum and re-counted
/// as it grows, and P99/max read the distribution without a sort.
#[derive(Debug, Clone, Default)]
struct Distribution {
    counts: BTreeMap<Decimal, u64>,
    total: u64,
    /// The P99 and the max in force over time.
    p99_log: ReferenceLog,
    max_log: ReferenceLog,
    /// Updates since the session began, for [`REFERENCE_EVERY`].
    updates: u64,
    /// The newest print time seen: a new reference takes force after it, so
    /// it reaches only marks not begun yet, whatever order prints arrive in.
    newest_ms: i64,
}

impl Distribution {
    fn insert(&mut self, quantity: Decimal) {
        *self.counts.entry(quantity).or_insert(0) += 1;
        self.total += 1;
    }

    /// Re-count an open aggregate that grew from `previous` to `grown`.
    fn replace(&mut self, previous: Decimal, grown: Decimal) {
        if let Some(count) = self.counts.get_mut(&previous) {
            *count -= 1;
            if *count == 0 {
                self.counts.remove(&previous);
            }
        }
        *self.counts.entry(grown).or_insert(0) += 1;
    }

    /// Log the P99 and the max as they stand after the print at `now_ms`, in
    /// force after the newest print seen,
    /// once the scale is warm ([`REFERENCE_WARM_UP`]), every
    /// [`REFERENCE_EVERY`] updates.
    fn observe(&mut self, now_ms: i64) {
        self.updates += 1;
        self.newest_ms = if self.updates == 1 {
            now_ms
        } else {
            self.newest_ms.max(now_ms)
        };
        if self.total < REFERENCE_WARM_UP || !self.updates.is_multiple_of(REFERENCE_EVERY) {
            return;
        }
        let (p99, max) = (self.p99(), self.max());
        let from_ms = self.newest_ms.saturating_add(1);
        self.p99_log.observe(from_ms, p99);
        self.max_log.observe(from_ms, max);
    }

    /// The P99 in force at `time_ms`; the live one while the scale is cold.
    fn p99_at(&self, time_ms: i64) -> Decimal {
        self.p99_log.at(time_ms).unwrap_or_else(|| self.p99())
    }

    /// The max in force at `time_ms`; the live one while the scale is cold.
    fn max_at(&self, time_ms: i64) -> Decimal {
        self.max_log.at(time_ms).unwrap_or_else(|| self.max())
    }

    fn max(&self) -> Decimal {
        self.counts
            .last_key_value()
            .map_or(Decimal::ZERO, |(quantity, _)| *quantity)
    }

    /// 99th-percentile quantity: over `n` quantities sorted ascending, the one at rank
    /// `ceil(99·n / 100)`.
    fn p99(&self) -> Decimal {
        if self.total == 0 {
            return Decimal::ZERO;
        }
        let rank = (99 * self.total).div_ceil(100);
        // Walking from the top touches ~1% of the distinct quantities: the
        // ascending rank `rank` is the descending rank `n − rank + 1`.
        let mut remaining = self.total - rank + 1;
        for (quantity, count) in self.counts.iter().rev() {
            if *count >= remaining {
                return *quantity;
            }
            remaining -= count;
        }
        Decimal::ZERO
    }

    /// Approximate bytes held — one entry per *distinct* quantity, the one
    /// part of a scale a long session grows without bound.
    fn approximate_bytes(&self) -> usize {
        self.counts.len() * size_of::<(Decimal, u64)>()
            + self.p99_log.approximate_bytes()
            + self.max_log.approximate_bytes()
    }
}

/// Accumulated distribution of session cluster quantities — the print scale.
///
/// Owned by [`LiquidityHistory`](super::history::LiquidityHistory), fed from
/// [`record_aggression`](super::history::LiquidityHistory::record_aggression),
/// read by the projection as the bubble size reference.
#[derive(Debug, Clone)]
pub struct SessionScale {
    bucket_width: Decimal,
    cluster_ms: i64,
    /// The still-growing cluster per (aggressor side, native bucket).
    open: BTreeMap<(u8, Decimal), OpenCluster>,
    distribution: Distribution,
}

impl SessionScale {
    /// An empty scale clustering at `bucket_width` and `cluster_ms`.
    ///
    /// A non-positive `bucket_width` degenerates to per-price clustering,
    /// mirroring how the grouping sweep treats it.
    #[must_use]
    pub fn new(bucket_width: Decimal, cluster_ms: i64) -> Self {
        Self {
            bucket_width,
            cluster_ms: cluster_ms.max(0),
            open: BTreeMap::new(),
            distribution: Distribution::default(),
        }
    }

    pub fn record(&mut self, timestamp_ms: i64, price: Decimal, quantity: Decimal, side: Side) {
        if quantity <= Decimal::ZERO {
            return;
        }
        let bucket = bucket_for(price, self.bucket_width);
        let key = (side_key(side), bucket);
        if self.cluster_ms > 0
            && let Some(open) = self.open.get_mut(&key)
            && timestamp_ms.saturating_sub(open.anchor_ms) <= self.cluster_ms
        {
            let previous = open.quantity;
            open.quantity += quantity;
            let grown = open.quantity;
            self.distribution.replace(previous, grown);
            self.distribution.observe(timestamp_ms);
            return;
        }
        // The previous cluster on this key (if any) is closed by displacement:
        // its quantity simply stays counted.
        self.open.insert(
            key,
            OpenCluster {
                anchor_ms: timestamp_ms,
                quantity,
            },
        );
        self.distribution.insert(quantity);
        self.distribution.observe(timestamp_ms);
    }

    /// Largest cluster quantity the session produced.
    #[must_use]
    pub fn max(&self) -> Decimal {
        self.distribution.max()
    }

    /// 99th-percentile cluster quantity.
    #[must_use]
    pub fn p99(&self) -> Decimal {
        self.distribution.p99()
    }

    /// The P99 in force at `time_ms` ([`ReferenceLog`]).
    #[must_use]
    pub fn p99_at(&self, time_ms: i64) -> Decimal {
        self.distribution.p99_at(time_ms)
    }

    /// The max in force at `time_ms` ([`ReferenceLog`]).
    #[must_use]
    pub fn max_at(&self, time_ms: i64) -> Decimal {
        self.distribution.max_at(time_ms)
    }

    /// Approximate bytes held by the accumulated distribution, counted so the
    /// history's memory estimate never hides it.
    #[must_use]
    pub fn approximate_bytes(&self) -> usize {
        self.distribution.approximate_bytes()
            + self.open.len() * size_of::<((u8, Decimal), OpenCluster)>()
    }

    #[cfg(test)]
    fn clusters(&self) -> u64 {
        self.distribution.total
    }
}

/// Accumulated distribution of per-minute, per-level totals — the pie scale.
///
/// Both sides sum into one total, because a pie is the one mark that carries
/// both sides of a price at once.
#[derive(Debug, Clone)]
pub struct SummaryScale {
    bucket_width: Decimal,
    /// The still-filling minute per native bucket.
    open: BTreeMap<Decimal, OpenWindow>,
    distribution: Distribution,
}

impl SummaryScale {
    /// An empty scale totalling per `bucket_width` level.
    #[must_use]
    pub fn new(bucket_width: Decimal) -> Self {
        Self {
            bucket_width,
            open: BTreeMap::new(),
            distribution: Distribution::default(),
        }
    }

    pub fn record(&mut self, timestamp_ms: i64, price: Decimal, quantity: Decimal) {
        if quantity <= Decimal::ZERO {
            return;
        }
        let bucket = bucket_for(price, self.bucket_width);
        let window_index = timestamp_ms.div_euclid(SUMMARY_WINDOW_MS);
        if let Some(open) = self.open.get_mut(&bucket)
            && open.window_index == window_index
        {
            let previous = open.quantity;
            open.quantity += quantity;
            let grown = open.quantity;
            self.distribution.replace(previous, grown);
            self.distribution.observe(timestamp_ms);
            return;
        }
        // The minute turned (or the level is new): the finished total stays
        // counted and a fresh one opens.
        self.open.insert(
            bucket,
            OpenWindow {
                window_index,
                quantity,
            },
        );
        self.distribution.insert(quantity);
        self.distribution.observe(timestamp_ms);
    }

    /// Largest per-minute level total the session produced.
    #[must_use]
    pub fn max(&self) -> Decimal {
        self.distribution.max()
    }

    /// 99th-percentile per-minute level total.
    #[must_use]
    pub fn p99(&self) -> Decimal {
        self.distribution.p99()
    }

    /// The P99 in force at `time_ms` ([`ReferenceLog`]).
    #[must_use]
    pub fn p99_at(&self, time_ms: i64) -> Decimal {
        self.distribution.p99_at(time_ms)
    }

    /// The max in force at `time_ms` ([`ReferenceLog`]).
    #[must_use]
    pub fn max_at(&self, time_ms: i64) -> Decimal {
        self.distribution.max_at(time_ms)
    }

    /// Approximate bytes held by the accumulated distribution.
    #[must_use]
    pub fn approximate_bytes(&self) -> usize {
        self.distribution.approximate_bytes() + self.open.len() * size_of::<(Decimal, OpenWindow)>()
    }
}

/// The native-bucket lower edge containing `price`; non-positive widths
/// degenerate to per-price, mirroring the grouping sweep.
fn bucket_for(price: Decimal, bucket_width: Decimal) -> Decimal {
    if bucket_width > Decimal::ZERO {
        (price / bucket_width).floor() * bucket_width
    } else {
        price
    }
}

fn side_key(side: Side) -> u8 {
    match side {
        Side::Buy => 0,
        Side::Sell => 1,
    }
}

#[cfg(test)]
#[path = "scale_tests.rs"]
mod scale_tests;
