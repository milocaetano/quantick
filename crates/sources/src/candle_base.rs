//! Which venue-candle base a chart folds from, and which one it is after.
//!
//! A chart folds every pane's prefix from one base of venue candles per
//! market — minutes, or days for panes cut at a day or longer — and keeps the
//! other one parked while it is not wanted. The decisions about those bases
//! are plain values and live here, below the application: which base the
//! panes want, whether a reply's candles may join the base held, what one
//! request asks the provider for, which parked base comes back, and whether
//! the provider's answer changed. The tab keeps one [`CandleBaseInterval`]
//! and carries out what it says.

use quantick_engine::Bar;

use crate::candles::{
    Minutes, MinutesAnswer, SeamLead, is_foldable, merge_older_candles, seam_lead,
    seam_minutes_wanted,
};
use crate::config::FeedCapabilities;
use crate::ohlcv::{
    OHLCV_BASE_INTERVAL_MS, OHLCV_DAILY_INTERVAL_MS, OHLCV_SLICE_SPAN_MS, OhlcvSlice,
    ohlcv_base_interval_for, ohlcv_span_for,
};

/// The interval of the candles held and of the candles wanted, the base the
/// panes stopped wanting, and the provider generations already acted on.
///
/// Held and wanted differ when a provider without daily candles answers a
/// daily request in minutes: the minutes are held and folded, the days stay
/// wanted, and only a change of what is *wanted* is a reason to fetch again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandleBaseInterval {
    held_ms: i64,
    wanted_ms: i64,
    /// A settled base kept while the panes want the other one, so a trip from
    /// 5m to 1d and back neither refetches the minutes nor loses what *load
    /// older* paged into them.
    parked: Option<ParkedBase>,
    /// The candle generations already acted on, minutes then days.
    seen_generations: (u64, u64),
    /// Where the one request for the seam lead's minutes stands.
    seam_minutes: SeamMinutes,
}

/// How many answers one seam stretch is asked for: the first, and one more
/// should it come back short or still not cover the stretch.
pub const SEAM_MINUTES_ASKS: u8 = 2;

/// The minutes a seam lead lacks (see [`crate::candles::seam_lead`]): under a
/// daily base the seam day's own candle overlaps the chart's trades, so the
/// stretch of it before the first trade comes from minutes, asked for beside
/// the days and kept parked; under a minute base, the stretch a base fetched
/// before the first trade does not reach. Asked for the stretch itself, up
/// to the first trade, so a complete answer vouches for every minute of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SeamMinutes {
    /// Whether a request is out, and whether its reply is still wanted.
    out: Option<Reply>,
    /// The stretch last asked for, and how many answers it has had.
    asked: Option<(SeamStretch, u8)>,
    /// What the minutes the seam reads can vouch for.
    answer: MinutesAnswer,
}

/// The reply to a seam-minutes request that is out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    /// Its candles go where the seam reads them.
    Wanted,
    /// Asked about minutes that are gone: discarded when it lands, and asked
    /// again — never taken for the base.
    Stale,
}

/// The stretch a seam-minutes request covers, both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SeamStretch {
    from_ms: i64,
    until_ms: i64,
}

impl Default for SeamMinutes {
    fn default() -> Self {
        Self {
            out: None,
            asked: None,
            answer: MinutesAnswer::Candles,
        }
    }
}

impl SeamMinutes {
    /// The minutes the seam reads are gone or replaced: a reply still out is
    /// stale, and nothing learned about them stands.
    fn question_changed(&mut self) {
        *self = Self {
            out: self.out.map(|_| Reply::Stale),
            ..Self::default()
        };
    }
}

/// What became of a reply to the seam-minutes request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeamMinutesTaken {
    /// Parked beside the daily base, or nothing to keep.
    Kept,
    /// Minutes the held minute base lacks: the caller merges them in.
    JoinBase(Vec<Bar>),
    /// A reply about minutes that are gone, dropped.
    Discarded,
}

impl SeamMinutesTaken {
    /// A stable token for the structured log.
    #[must_use]
    pub const fn token(&self) -> &'static str {
        match self {
            Self::Kept => "parked_beside_the_days",
            Self::JoinBase(_) => "joined_the_minute_base",
            Self::Discarded => "discarded_stale",
        }
    }
}

/// The wish a seam's own minutes are parked under: none. They cover a day at
/// most, so no pane wanting minutes gets them back as its base.
const SEAM_ONLY_MS: i64 = 0;

/// A settled base the panes stopped wanting.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParkedBase {
    /// The interval it was wanted at — the one that brings it back.
    wanted_ms: i64,
    /// The interval its candles were served at.
    held_ms: i64,
    bars: Vec<Bar>,
    /// Whether a *load older* through it had already found the record's start.
    older_exhausted: bool,
}

/// A base handed back by [`CandleBaseInterval::swap_parked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredBase {
    /// The candles, as they were when parked.
    pub bars: Vec<Bar>,
    /// Whether *load older* had already found the record's start.
    pub older_exhausted: bool,
}

impl Default for CandleBaseInterval {
    fn default() -> Self {
        Self {
            held_ms: OHLCV_BASE_INTERVAL_MS,
            wanted_ms: OHLCV_BASE_INTERVAL_MS,
            parked: None,
            seen_generations: (0, 0),
            seam_minutes: SeamMinutes::default(),
        }
    }
}

/// What one candle request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandleAsk {
    /// The base interval asked for.
    pub interval_ms: i64,
    /// How far back one request reaches at that interval.
    pub span_ms: i64,
    /// How much of the span one reply should cover, if sliced at all.
    pub slice_ms: Option<i64>,
    /// The newest millisecond asked for; `None` is the live edge.
    pub before_ms: Option<i64>,
}

impl CandleBaseInterval {
    /// The base the panes want: days when every pane that wants venue
    /// candles is cut at a day or longer, minutes as soon as one is not.
    ///
    /// `panes` yields each pane's time interval, `None` for a pane cut by
    /// trades, which wants the venue's minutes only under a `lead_in`. A pane
    /// whose interval no minute folds to (sub-minute, 90s) wants nothing. One
    /// base per chart, so a split showing 5m beside 1d reads both from
    /// minutes, over the minute reach.
    #[must_use]
    pub fn wanted_for(panes: impl IntoIterator<Item = Option<i64>>, lead_in: bool) -> i64 {
        panes
            .into_iter()
            .filter_map(|interval| match interval {
                Some(ms) if is_foldable(OHLCV_BASE_INTERVAL_MS, ms) => {
                    Some(ohlcv_base_interval_for(ms))
                }
                Some(_) => None,
                None => lead_in.then_some(OHLCV_BASE_INTERVAL_MS),
            })
            .min()
            .unwrap_or(OHLCV_BASE_INTERVAL_MS)
    }

    /// The interval the candles held were served at.
    #[must_use]
    pub fn held_ms(&self) -> i64 {
        self.held_ms
    }

    /// The interval the chart is after.
    #[must_use]
    pub fn wanted_ms(&self) -> i64 {
        self.wanted_ms
    }

    /// After a change of wish ([`Self::want`] returned `was_ms`): park the
    /// settled base the panes stopped wanting, and hand back the one parked
    /// for the base they want now, if there is one.
    ///
    /// `settled` is `None` while a request is out — a base still filling is
    /// not worth keeping, and its remaining slices are dropped as stale. A
    /// base handed back restores the interval its candles were served at.
    pub fn swap_parked(
        &mut self,
        was_ms: i64,
        settled: Option<Vec<Bar>>,
        older_exhausted: bool,
    ) -> Option<RestoredBase> {
        let wanted_ms = self.wanted_ms;
        let restored = self.parked.take_if(|parked| parked.wanted_ms == wanted_ms);
        if let Some(bars) = settled {
            self.parked = Some(ParkedBase {
                wanted_ms: was_ms,
                held_ms: self.held_ms,
                bars,
                older_exhausted,
            });
        }
        // A new base, a new question: an answer still out is stale.
        self.seam_minutes.question_changed();
        restored.map(|parked| {
            self.held_ms = parked.held_ms;
            RestoredBase {
                bars: parked.bars,
                older_exhausted: parked.older_exhausted,
            }
        })
    }

    /// Forget the parked base: it described another market.
    pub fn drop_parked(&mut self) {
        self.parked = None;
        self.seam_minutes = SeamMinutes::default();
    }

    /// The channel any request went out on is gone, with its replies: a
    /// seam-minutes request out will never be answered, so it may go out
    /// again on the new one. What is held still stands.
    pub fn channel_dropped(&mut self) {
        self.seam_minutes.out = None;
        self.seam_minutes.asked = None;
    }

    /// Take the provider's generations; whether the answer to the base
    /// wanted changed since the last call. A parked base whose own answer
    /// changed is dropped — it is the old answer, and wanting it again asks.
    pub fn observe(&mut self, capabilities: &FeedCapabilities) -> bool {
        let now = (
            capabilities.ohlcv_generation,
            capabilities.ohlcv_daily_generation,
        );
        let seen = std::mem::replace(&mut self.seen_generations, now);
        let moved = |interval_ms: i64| {
            if interval_ms >= OHLCV_DAILY_INTERVAL_MS {
                seen.1 != now.1
            } else {
                seen.0 != now.0
            }
        };
        let parked_moved = self
            .parked
            .as_ref()
            .is_some_and(|parked| moved(parked.wanted_ms));
        if parked_moved {
            self.parked = None;
        }
        let wanted_moved = moved(self.wanted_ms);
        // The minutes a seam reads went with either; a reply still out about
        // them is stale, and is never taken for the base.
        if parked_moved || wanted_moved {
            self.seam_minutes.question_changed();
        }
        wanted_moved
    }

    /// Make the next [`Self::observe`] see a change, whatever is published.
    pub fn forget_generations(&mut self) {
        self.seen_generations = (u64::MAX, u64::MAX);
    }

    /// Record what the panes want now; the previous wish when it changed.
    pub fn want(&mut self, wanted_ms: i64) -> Option<i64> {
        let was = self.wanted_ms;
        self.wanted_ms = wanted_ms;
        (was != wanted_ms).then_some(was)
    }

    /// Whether a reply's candles at `interval_ms` may join the base, and the
    /// interval the base is held at when they may not.
    ///
    /// The first candles held set the base's interval — as served, which for
    /// a provider without daily candles is minutes under a daily request.
    /// After that every slice has to match: one base, one interval, or a fold
    /// would read some bars at the wrong size. A reply with no bars changes
    /// nothing and is always admitted.
    ///
    /// # Errors
    ///
    /// The interval the base expects, when these candles are at another.
    pub fn admit(
        &mut self,
        interval_ms: i64,
        base_is_empty: bool,
        has_bars: bool,
    ) -> Result<(), i64> {
        if !has_bars {
            return Ok(());
        }
        let expected = if base_is_empty {
            interval_ms
        } else {
            self.held_ms
        };
        if interval_ms <= 0 || interval_ms != expected {
            return Err(expected);
        }
        self.held_ms = interval_ms;
        Ok(())
    }

    /// The minutes parked beside a daily base, if any.
    #[must_use]
    pub fn parked_minutes(&self) -> Option<&[Bar]> {
        self.parked
            .as_ref()
            .filter(|parked| parked.held_ms < OHLCV_DAILY_INTERVAL_MS)
            .map(|parked| parked.bars.as_slice())
    }

    /// The seam lead of a pane cut at `interval_ms` whose first trade is
    /// `first_trade_ms`: from `held`, the base held, and — under a daily
    /// base — the minutes parked beside it, with what their answer vouches
    /// for.
    #[must_use]
    pub fn seam_lead(&self, held: &[Bar], first_trade_ms: i64, interval_ms: i64) -> SeamLead {
        let (days, minutes) = self.seam_inputs(held);
        seam_lead(days, minutes, first_trade_ms, interval_ms)
    }

    /// The days and the minutes a seam lead reads: under a daily base the
    /// base and the minutes parked beside it, under a minute base the base.
    fn seam_inputs<'a>(&'a self, held: &'a [Bar]) -> (Option<&'a [Bar]>, Option<Minutes<'a>>) {
        let answer = self.seam_minutes.answer;
        let minutes = |candles| Minutes { candles, answer };
        if self.held_ms >= OHLCV_DAILY_INTERVAL_MS {
            (Some(held), self.parked_minutes().map(minutes))
        } else {
            (None, Some(minutes(held)))
        }
    }

    /// The one request for the minutes a seam lead lacks, when one does:
    /// `seams` yields each time pane's first trade and interval. It covers
    /// the stretch the leads lack up to the first trade, unsliced — a day at
    /// most, not the minute base's week. One at a time, and at most
    /// [`SEAM_MINUTES_ASKS`] answers for one stretch: a stretch still not
    /// covered after that stays a named absence.
    #[must_use]
    pub fn seam_minutes_ask(
        &self,
        held: &[Bar],
        seams: impl IntoIterator<Item = (i64, i64)>,
    ) -> Option<CandleAsk> {
        let on_days = self.held_ms >= OHLCV_DAILY_INTERVAL_MS;
        if on_days && self.wanted_ms < OHLCV_DAILY_INTERVAL_MS || self.seam_minutes.out.is_some() {
            return None;
        }
        let stretch = seams
            .into_iter()
            .filter_map(|(first_trade_ms, interval_ms)| {
                let (days, minutes) = self.seam_inputs(held);
                let from_ms = seam_minutes_wanted(days, minutes, first_trade_ms, interval_ms)?;
                Some(SeamStretch {
                    from_ms,
                    until_ms: first_trade_ms,
                })
            })
            .reduce(|one, other| SeamStretch {
                from_ms: one.from_ms.min(other.from_ms),
                until_ms: one.until_ms.max(other.until_ms),
            })?;
        let spent = matches!(
            self.seam_minutes.asked,
            Some((asked, answers)) if asked == stretch && answers >= SEAM_MINUTES_ASKS
        );
        (!spent).then_some(CandleAsk {
            interval_ms: OHLCV_BASE_INTERVAL_MS,
            span_ms: stretch.until_ms.saturating_sub(stretch.from_ms).max(1),
            slice_ms: None,
            before_ms: Some(stretch.until_ms),
        })
    }

    /// The seam-minutes request `ask` went out: its replies go to
    /// [`Self::take_seam_minutes`].
    pub fn seam_minutes_sent(&mut self, ask: &CandleAsk) {
        let until_ms = ask.before_ms.unwrap_or(i64::MAX);
        let stretch = SeamStretch {
            from_ms: until_ms.saturating_sub(ask.span_ms),
            until_ms,
        };
        let answers = match self.seam_minutes.asked {
            Some((asked, answers)) if asked == stretch => answers,
            _ => 0,
        };
        self.seam_minutes.asked = Some((stretch, answers));
        self.seam_minutes.out = Some(Reply::Wanted);
    }

    /// Whether the seam-minutes request is out: its reply, stale or not, is
    /// [`Self::take_seam_minutes`]'s, never the base's.
    #[must_use]
    pub fn seam_minutes_out(&self) -> bool {
        self.seam_minutes.out.is_some()
    }

    /// A reply to the seam-minutes request. Under a daily base its minutes
    /// join the parked slot — an empty complete answer included, since it
    /// says nothing traded; under a minute base they are handed back to join
    /// the base. A complete answer vouches for the stretch asked, a short one
    /// for nothing it lacks. A refusal was not served, so the request may go
    /// out again; a stale reply is dropped.
    pub fn take_seam_minutes(
        &mut self,
        interval_ms: i64,
        bars: Vec<Bar>,
        slice: OhlcvSlice,
    ) -> SeamMinutesTaken {
        let Some(reply) = self.seam_minutes.out else {
            return SeamMinutesTaken::Discarded;
        };
        if slice.is_last() {
            self.seam_minutes.out = None;
        }
        if reply == Reply::Stale || slice == OhlcvSlice::Refused {
            return SeamMinutesTaken::Discarded;
        }
        let served = interval_ms == OHLCV_BASE_INTERVAL_MS;
        if let (OhlcvSlice::Last { complete }, Some((stretch, answers))) =
            (slice, self.seam_minutes.asked.as_mut())
        {
            *answers = answers.saturating_add(1);
            if served {
                // A short answer joining minutes held vouches for nothing.
                self.seam_minutes.answer = if complete {
                    MinutesAnswer::Covers {
                        from_ms: stretch.from_ms,
                        until_ms: stretch.until_ms,
                    }
                } else {
                    MinutesAnswer::Short
                };
            }
        }
        if !served {
            return SeamMinutesTaken::Kept;
        }
        if self.held_ms < OHLCV_DAILY_INTERVAL_MS {
            return SeamMinutesTaken::JoinBase(bars);
        }
        match &mut self.parked {
            Some(parked) if parked.held_ms == OHLCV_BASE_INTERVAL_MS => {
                merge_older_candles(&mut parked.bars, bars);
            }
            _ => {
                self.parked = Some(ParkedBase {
                    wanted_ms: SEAM_ONLY_MS,
                    held_ms: OHLCV_BASE_INTERVAL_MS,
                    bars,
                    older_exhausted: false,
                });
            }
        }
        SeamMinutesTaken::Kept
    }

    /// The seam-minutes reply was dropped as stale: ask again if needed.
    pub fn forget_seam_minutes(&mut self) {
        self.seam_minutes.out = None;
    }

    /// The request for the base wanted. Progressive slicing paints a week of
    /// minutes in steps; five years of days is two venue pages, which slicing
    /// would only cut into more replies.
    #[must_use]
    pub fn ask(&self, progressive: bool) -> CandleAsk {
        CandleAsk {
            interval_ms: self.wanted_ms,
            span_ms: ohlcv_span_for(self.wanted_ms),
            slice_ms: (progressive && self.wanted_ms < OHLCV_DAILY_INTERVAL_MS)
                .then_some(OHLCV_SLICE_SPAN_MS),
            before_ms: None,
        }
    }
}

#[cfg(test)]
#[path = "candle_base_tests.rs"]
mod candle_base_tests;
