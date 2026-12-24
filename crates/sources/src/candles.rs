//! Venue candles on the chart's side of the port: folding them up to a
//! coarser interval, putting an older slice in front of the ones held, and
//! trimming them to the seam where the chart's own bars begin.
//!
//! [`fold`] groups **by time**: every provider delivers candle history at a
//! base interval ([`crate::ohlcv::OHLCV_BASE_INTERVAL_MS`], a minute, or
//! [`crate::ohlcv::OHLCV_DAILY_INTERVAL_MS`] for a pane cut at a day or longer) and
//! the time pane shows whatever its header asks for, so folding locally is
//! what makes changing that free — a chip click is a different fold over bars
//! already held, not a round trip to a venue. The buckets are the engine's own
//! ([`quantick_engine::time_bucket`]): a day at 00:00 UTC, a week from Monday,
//! a calendar month — the law the forming bar on the same pane is cut by, so
//! history and live meet at the seam. The row merge lives in [`merge_into`],
//! for the reason `Bar::extend` is public in the engine: the summary of a run
//! of bars is a fact about those bars, and a second implementation of it is a
//! second answer waiting to drift.
//!
//! What this module deliberately does **not** offer: folding bars by count
//! for display. One bar is one candle at every zoom (`crate::viewport`) —
//! a trader must be able to trust that every candle on screen is exactly one
//! bar of the rule they configured, and a fold on the way to the screen would
//! break that somewhere.
//!
//! Pure and deterministic — same bars in, same bars out, no clock and no
//! iteration-order dependence. That is what lets a chip click be tested
//! without a feed and re-run without drift.

use quantick_engine::Bar;
use quantick_engine::time_bucket::{
    DAY_MS, TimeBucketLaw, WEEK_MS, calendar_months, time_bucket_start,
};

mod seam_lead;
pub use seam_lead::{Minutes, MinutesAnswer, SeamLead, seam_lead, seam_minutes_wanted};

/// Whether `interval_ms` can be folded to from `base_interval_ms` candles.
///
/// A whole number of base candles or nothing: 5m and 1h are exact unions of
/// minutes, 90s and 100ms are not, and a bucket built from a fraction of a
/// candle would be inventing where the missing part went. The sub-minute range
/// simply gets no prefix — an honest absence rather than an approximation.
/// Weeks and calendar months open on a day boundary, so any base that tiles a
/// day folds to them; a daily base folds to nothing shorter than a day.
#[must_use]
pub fn is_foldable(base_interval_ms: i64, interval_ms: i64) -> bool {
    if base_interval_ms <= 0 {
        return false;
    }
    let tiles_a_day = base_interval_ms <= DAY_MS && DAY_MS % base_interval_ms == 0;
    if calendar_months(interval_ms).is_some() || (interval_ms > 0 && interval_ms % WEEK_MS == 0) {
        return tiles_a_day;
    }
    interval_ms >= base_interval_ms && interval_ms % base_interval_ms == 0
}

/// The instant that places a venue candle in a bucket: the middle of the span
/// it covers.
///
/// For a candle aligned to the bucket law — every minute, and a daily candle
/// opening at 00:00 UTC — this is the bucket its `open_time` names, so nothing
/// moves. It matters for a daily candle cut at a server's own midnight
/// (MetaTrader's D1 on a server three hours ahead of UTC opens at 21:00 the
/// day before): the candle lands in the UTC day holding most of it rather
/// than the one its first hours fall in, and [`fold`] stamps it inside that
/// day.
#[must_use]
pub fn placement_ms(bar: &Bar) -> i64 {
    let span = bar.close_time.saturating_sub(bar.open_time).max(0);
    bar.open_time.saturating_add(span / 2)
}

/// Fold `base` candles, each `base_interval_ms` long, up to `interval_ms`, or
/// return nothing when the interval is not a whole number of base candles.
///
/// Bars are bucketed by the engine's bucket law at their [`placement_ms`] —
/// the epoch-aligned window for a fixed interval, Monday 00:00 UTC for weeks
/// and the calendar month for months — which is the same alignment a venue
/// uses for its own coarser candles. Each bucket takes the first bar's open,
/// the highest high, the lowest low and the latest-closing bar's close; volumes and
/// trade counts add up.
///
/// `base` is expected ascending by `open_time`, as every provider delivers it.
/// One out of order never opens a bar back in time or moves a close back: a
/// bar placed in an earlier bucket joins the forming one (extremes, volume),
/// and a close follows [`Bar::absorb`]'s latest-stamp rule.
/// [`fold_counting_late`] also counts those bars.
/// Buckets with nothing in them are skipped rather than emitted flat — the
/// engine's empty-interval rule, kept across the fold: a gap is the honest
/// record that nothing traded.
///
/// A folded bar's stamps stay inside the bucket it was placed in. A candle
/// cut at a server's midnight reaches across the UTC boundary, and keeping its
/// raw `open_time` would stamp a UTC day's bar on the evening before — where
/// the crosshair and every slot lookup would put it beside an intraday pane's
/// previous day. The clamp moves only a stamp that lay outside the bucket; the
/// feed says once per block that its days are the server's (the
/// `MT5_RATES_SERVER_DAY` event), so the re-cut is labelled, not silent.
///
/// A bar folded from daily candles is stamped on its UTC bucket — opening at
/// its start and closing on its last millisecond, the span a candle covers —
/// because a daily candle's own stamps are the server's midnights, not the
/// moment anything traded: a B3 day would otherwise open at 03:00 and a month
/// on its first trading day.
#[must_use]
pub fn fold(base: &[Bar], base_interval_ms: i64, interval_ms: i64) -> Vec<Bar> {
    fold_counting_late(base, base_interval_ms, interval_ms).0
}

/// [`fold`], with how many `base` bars arrived out of order: placed in a bucket
/// before the forming one, or closing before the forming bar's close. Each
/// joined the forming bar without moving its close, as the live builder takes
/// a late print (`BarBuilderDiagnostics::late_prints`); the count labels them.
#[must_use]
pub fn fold_counting_late(
    base: &[Bar],
    base_interval_ms: i64,
    interval_ms: i64,
) -> (Vec<Bar>, u64) {
    if !is_foldable(base_interval_ms, interval_ms) || base.is_empty() {
        return (Vec::new(), 0);
    }
    let mut out: Vec<Bar> = Vec::with_capacity(
        base.len()
            / usize::try_from(interval_ms / base_interval_ms)
                .unwrap_or(1)
                .max(1)
            + 1,
    );
    let Some(law) = TimeBucketLaw::of(interval_ms) else {
        return (Vec::new(), 0);
    };
    let mut open_bucket: Option<(i64, i64)> = None;
    let mut late = 0_u64;
    for bar in base {
        let bucket = law.start(placement_ms(bar));
        match (open_bucket, out.last_mut()) {
            // Same bucket as the bar before it: merge in. A bar placed in an
            // earlier bucket joins too, as the live builder takes a late
            // print: never a bar back in time, never a close moved back.
            (Some((current, end)), Some(folded)) if bucket <= current => {
                if bucket < current || bar.close_time < folded.close_time {
                    late = late.saturating_add(1);
                }
                merge_into(folded, bar);
                folded.close_time = folded.close_time.min(end - 1);
            }
            // A new bucket starts a new bar, keeping the base candle's own
            // `open_time` rather than the window's start: the first minute
            // that traded is when this bar opened, and rounding it down to the
            // bucket would claim a price at a moment nothing printed. The
            // bucket is what groups; the stamp stays the market's — clamped
            // into the bucket only where the candle reached outside it.
            _ => {
                let end = law.end(bucket);
                open_bucket = Some((bucket, end));
                let mut opened = bar.clone();
                opened.open_time = opened.open_time.clamp(bucket, end - 1);
                opened.close_time = opened.close_time.clamp(opened.open_time, end - 1);
                out.push(opened);
            }
        }
    }
    if base_interval_ms >= DAY_MS {
        stamp_on_buckets(&mut out, interval_ms);
    }
    (out, late)
}

/// Stamp each bar on the `interval_ms` bucket it is placed in: opening at
/// its start and closing on its last millisecond. A bar folded from daily
/// candles takes it, and so does a venue's own week or month read unfolded —
/// a month candle stamped with a nominal month's length would close a
/// February in March.
pub fn stamp_on_buckets(bars: &mut [Bar], interval_ms: i64) {
    let Some(law) = TimeBucketLaw::of(interval_ms) else {
        return;
    };
    for bar in bars {
        bar.open_time = law.start(placement_ms(bar));
        bar.close_time = law.end(bar.open_time) - 1;
    }
}

/// Whether the oldest of `base` candles opens after the `interval_ms` bucket
/// it folds into: the start of the record cuts into that bucket, so the
/// folded bar knowingly holds only part of it.
#[must_use]
pub fn starts_inside_bucket(base: &[Bar], base_interval_ms: i64, interval_ms: i64) -> bool {
    let (Some(first), Some(law)) = (base.first(), TimeBucketLaw::of(interval_ms)) else {
        return false;
    };
    let placed = placement_ms(first);
    law.start(placed) < time_bucket_start(placed, base_interval_ms)
}

/// Merge `bar` into the bar it is being folded with — [`Bar::absorb`], the
/// engine's one summary of a run of bars. Exact arithmetic on the numbers
/// already held: a folded bar states nothing the bars in it did not.
///
/// `bar` may close before `folded` (an out-of-order candle): it then adds its
/// extremes and volume, and `folded` keeps its close and stamp.
pub fn merge_into(folded: &mut Bar, bar: &Bar) {
    folded.absorb(bar);
}

/// The start of the `interval_ms` window containing `time_ms` — the engine's
/// bucket law ([`time_bucket_start`]), so a fold and the live builder agree on
/// every boundary.
///
/// Floor-divided, so a negative timestamp (a fixture before 1970, never a real
/// market) lands in the window below it rather than rounding toward zero into
/// the wrong bucket.
#[must_use]
pub fn bucket_start(time_ms: i64, interval_ms: i64) -> i64 {
    time_bucket_start(time_ms, interval_ms)
}

/// Put an older slice of venue candles in front of the ones already held,
/// keeping the base ascending by `open_time` and free of duplicates.
///
/// The fast path is the one progressive loading actually produces: the slice
/// is strictly older than everything held, so it is spliced in front and the
/// order is already right. The merge below exists for the case the port
/// permits but no provider aims for — a window that overlaps what is held,
/// through a venue re-reporting a bucket at a boundary. There the candle
/// already on screen wins: it is the one the trader has been reading, and a
/// bar that redraws itself for no visible reason is worse than a bar fetched
/// a second apart from an identical twin.
pub fn merge_older_candles(base: &mut Vec<Bar>, older: Vec<Bar>) {
    let disjoint = match (older.last(), base.first()) {
        (Some(newest_incoming), Some(oldest_held)) => {
            newest_incoming.open_time < oldest_held.open_time
        }
        _ => true,
    };
    if disjoint {
        base.splice(0..0, older);
        return;
    }
    let mut merged: std::collections::BTreeMap<i64, Bar> =
        older.into_iter().map(|bar| (bar.open_time, bar)).collect();
    for bar in base.drain(..) {
        merged.insert(bar.open_time, bar);
    }
    *base = merged.into_values().collect();
}

/// Drop venue bars that overlap the trade-derived series.
///
/// The two series meet at a seam, and the composed chart is only searchable if
/// `open_time` never decreases across it. A venue candle covering the same
/// window as the first engine bar would sit *after* it in time while sitting
/// before it in slot order, so every venue bucket from that one on is dropped:
/// what the app cut from prints is the better record of that window anyway.
///
/// With no engine bars yet the whole prefix stands — there is nothing to
/// overlap.
pub fn trim_to_seam(
    mut folded: Vec<Bar>,
    first_engine_bar: Option<&Bar>,
    partial: Option<&Bar>,
    interval_ms: i64,
) -> Vec<Bar> {
    let Some(seam) = seam_bucket_ms(first_engine_bar, partial, interval_ms) else {
        return folded;
    };
    folded.retain(|bar| before_seam(bar, seam, interval_ms));
    folded
}

/// The same trim over a block the caller only has on loan.
///
/// Two functions rather than one taking a `Cow`, because they pay for
/// different things and both paths are on the diet. The owning one above trims
/// a vector [`fold`] just built and is about to drop — a `retain` there
/// copies nothing at all. This one is handed the venue's whole base, which the
/// tab keeps, so it copies out only the bars that survive rather than cloning a
/// week of minutes in order to throw most of them away.
pub fn trim_borrowed_to_seam(
    base: &[Bar],
    first_engine_bar: Option<&Bar>,
    partial: Option<&Bar>,
    interval_ms: i64,
) -> Vec<Bar> {
    let Some(seam) = seam_bucket_ms(first_engine_bar, partial, interval_ms) else {
        return base.to_vec();
    };
    base.iter()
        .filter(|bar| before_seam(bar, seam, interval_ms))
        .cloned()
        .collect()
}

/// Whether a venue candle sits wholly before the seam bucket — the one test
/// both trims apply. By the bucket the candle is placed in, not its stamp: a
/// server-day candle opening the evening before still covers the seam's own
/// day.
fn before_seam(bar: &Bar, seam: i64, interval_ms: i64) -> bool {
    bucket_start(placement_ms(bar), interval_ms) < seam
}

/// Where the venue's candles have to stop for the pane's own bars to begin, or
/// `None` when there are no bars yet and the whole block stands.
///
/// Buckets, not stamps. A venue candle's `open_time` is its bucket start; an
/// engine bar's is its *first trade*, which sits strictly inside the bucket.
/// Comparing the two raw would keep the venue candle covering the same window
/// and put a later-closing bar in an earlier slot.
///
/// One owner for the rule, so the two trims above cannot drift apart about
/// where the seam is.
fn seam_bucket_ms(
    first_engine_bar: Option<&Bar>,
    partial: Option<&Bar>,
    interval_ms: i64,
) -> Option<i64> {
    let first = first_engine_bar.or(partial)?;
    Some(bucket_start(first.open_time, interval_ms))
}

/// Whether the chart can reach further back for venue candles, and when it
/// cannot, why — the tab answers it from what it holds and asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OlderCandles {
    /// Another span can be asked for.
    Available,
    /// This feed publishes no candle history at all.
    FeedServesNone,
    /// Nothing on this chart is cut by time, so no venue candle was ever
    /// wanted — the prefix follows what a pane *shows*, not which pane it is.
    NoChartCutByTime,
    /// A request is out; the answer is what to wait for.
    Fetching,
    /// The opening span has not landed yet. There is nothing to reach back
    /// *from* until it does.
    NotArrivedYet,
    /// A reach-back came back complete with nothing older in it. That is the
    /// venue's record, or the provider's, and it is the one reason here that
    /// had to be learned by asking.
    RecordStartsHere,
}

impl OlderCandles {
    /// Whether the control is live.
    #[must_use]
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }

    /// The word `feed.status` and `feed.candles.load_older` answer.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::FeedServesNone => "feed_serves_none",
            Self::NoChartCutByTime => "no_chart_cut_by_time",
            Self::Fetching => "fetching",
            Self::NotArrivedYet => "not_arrived_yet",
            Self::RecordStartsHere => "record_starts_here",
        }
    }

    /// What to tell the trader hovering a control this state disabled.
    /// `None` when it is not disabled.
    #[must_use]
    pub const fn why_not(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::FeedServesNone => Some("this feed publishes no candle history"),
            Self::NoChartCutByTime => Some(
                "no chart here is cut by time, so there are no venue candles \
                 to extend — switch on the venue lead-in to put them in front \
                 of a chart cut by trades",
            ),
            Self::Fetching => Some("a request is already out; this is what it is fetching"),
            Self::NotArrivedYet => Some("the first span has not arrived yet"),
            Self::RecordStartsHere => Some("this is as far back as the venue's record goes"),
        }
    }
}

#[cfg(test)]
#[path = "candles_tests.rs"]
mod candles_tests;
