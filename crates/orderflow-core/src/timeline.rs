//! Piecewise time projection over equal-width alternative-bar slots.

use quantick_engine::Bar;

use crate::constants::{DEFAULT_RESERVE_MS, MIN_LANE_SPAN_MS, RESERVE_SAMPLE_BARS};

/// The most depth the native tape reads beyond each side of its window, in
/// lane windows: enough for a lane about 2.3 insets wide; the rest is a
/// labelled gap (the projection's `BOOK_BEYOND_LEAD`).
pub const MAX_LEAD_SHARE: f64 = 8.0;

/// A timestamp located inside one equal-width bar slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelinePosition {
    /// Global bar index supplied to [`BarTimeline::from_bars`].
    pub bar_index: usize,
    /// Fraction within this bar's visual slot, in `[0, 1]`.
    pub fraction: f64,
    /// Position across the complete supplied timeline, in `[0, 1]`.
    pub normalized: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    bar_index: usize,
    start_ms: i64,
    end_ms: i64,
}

/// How much market time the live lane shows: the typical duration of the recent
/// closed bars.
///
/// Constant per frame, which is what makes the lane a tape: a print enters at the live
/// edge and slides left at a fixed pixels-per-ms rate for exactly this long. Derived
/// from the bars so the lane holds roughly one bar's worth of flow on any instrument,
/// without being tied to a bar, whose close would empty it.
#[must_use]
pub fn reserved_span_ms(closed: &[Bar]) -> i64 {
    let mut durations: Vec<i64> = closed
        .iter()
        .rev()
        .take(RESERVE_SAMPLE_BARS)
        .map(|bar| bar.close_time.saturating_sub(bar.open_time).max(1))
        .collect();
    let typical = if durations.is_empty() {
        DEFAULT_RESERVE_MS
    } else {
        durations.sort_unstable();
        durations[durations.len() / 2]
    };
    typical.max(MIN_LANE_SPAN_MS)
}

/// The rolling window of market time drawn to the right of every bar slot.
///
/// It always ends at the live edge and covers the same span, so it belongs to no bar:
/// a print leaves through the left edge into its bar's slot, and a bar closing empties
/// and restarts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lane {
    start_ms: i64,
    end_ms: i64,
    reference_ms: i64,
    /// Market time before `start_ms` the native tape draws its book over,
    /// left of its oldest dot ([`BarTimeline::with_lane_lead_ms`]).
    lead_ms: i64,
    /// Whether that lead stopped at its cap, short of the inset it pads
    /// ([`BarTimeline::with_lane_lead_capped`]).
    lead_capped: bool,
}

/// One bar slot and the market time it represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotSpan {
    /// Position among the timeline's regions, for [`BarTimeline::slot_bounds`].
    pub index: usize,
    /// Global bar index of the bar this slot draws.
    pub bar_index: usize,
    /// Exchange timestamp the slot opens at.
    pub start_ms: i64,
    /// Exchange timestamp the slot ends at.
    pub end_ms: i64,
}

/// The live edge, as one visible slice of bars sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveEdge {
    /// Newest instant any recorded stream has reached.
    pub now_ms: i64,
    /// Market time the lane shows, ending at [`now_ms`](Self::now_ms).
    pub window_ms: i64,
    /// The automatic reference [`window_ms`](Self::window_ms) was resolved
    /// against: the recent bars' typical duration ([`reserved_span_ms`]).
    /// Carried beside the resolved window because their ratio is what the lane's
    /// clustering scales by; without it a pinned window has nothing to be wide against.
    pub reference_ms: i64,
    /// Whether the last bar supplied is the newest bar of the series.
    ///
    /// Only then may its slot be stretched to the live edge: the lane keeps running
    /// while the candles are panned into history, and stretching the last *visible*
    /// bar to now would draw later bars' prints inside it.
    pub on_newest_bar: bool,
}

impl LiveEdge {
    /// An edge at `now_ms` showing `window_ms`, resolved against itself and on
    /// the newest bar: the common case, which callers vary with `..`.
    #[must_use]
    pub const fn new(now_ms: i64, window_ms: i64) -> Self {
        Self {
            now_ms,
            window_ms,
            reference_ms: window_ms,
            on_newest_bar: true,
        }
    }
}

/// When each bar's slot starts, in time order: at its open, unless the bar is
/// out of time order.
///
/// A late bar opens before the slot ahead of it. A bar stamped ahead opens
/// after the next one does; the bar before it, or for the first bar the third,
/// tells it from a good bar with a late one behind it. Either starts once the
/// bar before it closed, but by the next bar's open: the bars after it keep
/// their slots.
///
/// Stamps alone cannot tell a first bar ahead of good ones from a good one
/// with only late bars behind it. It is taken for ahead, so in the second case
/// its own prints and book may be in no slot.
fn slot_starts(bars: &[&Bar]) -> Vec<i64> {
    let mut starts: Vec<i64> = Vec::with_capacity(bars.len());
    // When the bar before closed, on its slot's clock.
    let mut closed_ms = 0;
    for (offset, bar) in bars.iter().enumerate() {
        let (mut start_ms, mut close_ms) = (bar.open_time, bar.close_time);
        let before = starts.last().copied();
        let next = (bars.get(offset + 1).map(|next| next.open_time))
            .filter(|&next| before.is_none_or(|before| next > before));
        let late = before.is_some_and(|before| start_ms < before);
        let ahead = next.is_some_and(|next| {
            next < start_ms
                && match before {
                    Some(_) => next >= closed_ms,
                    None => (bars.get(2)).is_none_or(|third| third.open_time < start_ms),
                }
        });
        if late || ahead {
            let by_next = |ms: i64| next.map_or(ms, |next| ms.min(next));
            let after = before.map(|before| closed_ms.max(before.saturating_add(1)));
            start_ms = by_next(after.unwrap_or(start_ms));
            close_ms = by_next(close_ms.max(start_ms));
        }
        closed_ms = close_ms;
        starts.push(start_ms);
    }
    starts
}

/// Mapping from exchange timestamps to the chart's equal-width bar slots, plus
/// the live lane past the last of them.
///
/// Internal boundaries are anchored by the next bar's slot start: its
/// `open_time`, unless it is out of time order. Therefore
/// book changes between two trades remain visible in the preceding slot
/// instead of disappearing into an unrepresented wall-clock gap.
#[derive(Debug, Clone, Default)]
pub struct BarTimeline {
    slots: Vec<Slot>,
    lane: Option<Lane>,
    full_lane_coverage: bool,
    /// The slots the cell cap is shared over ([`Self::with_cap_slots`]).
    cap_slots: usize,
    /// Whether the last slot is the newest bar's, stretched to the live edge.
    forming_stretches: bool,
}

impl BarTimeline {
    /// Build a timeline from closed bars and an optional forming bar.
    ///
    /// `first_bar_index` lets a visible slice retain global chart indices.
    /// Supplying a [`LiveEdge`] appends the live lane, covering the window of
    /// market time that ends at it.
    ///
    /// Bars keep the order they are supplied in. A print stamped late or ahead
    /// may open one out of time order
    /// ([`quantick_engine::BarBuilderDiagnostics::late_prints`]); it is fitted
    /// between its neighbours here, so the slots never run backwards.
    #[must_use]
    pub fn from_bars(
        first_bar_index: usize,
        closed: &[Bar],
        partial: Option<&Bar>,
        live: Option<LiveEdge>,
    ) -> Self {
        let bars: Vec<&Bar> = closed.iter().chain(partial).collect();
        let mut slots = Vec::with_capacity(bars.len());
        let starts = slot_starts(&bars);

        for (offset, (bar, &start_ms)) in bars.iter().zip(&starts).enumerate() {
            let natural_end = starts.get(offset + 1).copied().unwrap_or(bar.close_time);
            let live_end = match live {
                Some(edge) if edge.on_newest_bar && offset + 1 == bars.len() => edge.now_ms,
                _ => natural_end,
            };
            let end_ms = natural_end.max(live_end).max(start_ms.saturating_add(1));
            slots.push(Slot {
                bar_index: first_bar_index + offset,
                start_ms,
                end_ms,
            });
        }

        // The lane belongs to the tape, not to a bar, which keeps a bar close from
        // resetting it.
        let lane = live.map(|edge| Lane {
            start_ms: edge.now_ms.saturating_sub(edge.window_ms.max(1)),
            end_ms: edge.now_ms,
            reference_ms: edge.reference_ms,
            lead_ms: 0,
            lead_capped: false,
        });
        Self {
            slots,
            lane,
            full_lane_coverage: false,
            cap_slots: 0,
            forming_stretches: live.is_some_and(|edge| edge.on_newest_bar) && !bars.is_empty(),
        }
    }

    /// Share the cell cap over `slots`, the most a window of this view's
    /// zoom spans, rather than over this window's own: a pan keeps it, so
    /// each sealed bar keeps its share ([`Self::cap_slots`]).
    #[must_use]
    pub fn with_cap_slots(mut self, slots: usize) -> Self {
        self.cap_slots = slots;
        self
    }

    /// The slots the cell cap is shared over: those
    /// [`Self::with_cap_slots`] named, never fewer than this window's.
    #[must_use]
    pub fn cap_slots(&self) -> usize {
        self.cap_slots.max(self.slots.len())
    }

    /// Keep the complete rolling tape when its earliest prints precede the
    /// supplied candle slice. Candle slots and their coverage stay unchanged.
    #[must_use]
    pub fn with_full_lane_coverage(mut self) -> Self {
        self.full_lane_coverage = true;
        self
    }

    /// Let the lane's book reach `lead_ms` of market time before the lane
    /// opens, on the lane's own clock: the book under the native tape's inset is this
    /// older depth, never the oldest column stretched. The lane still opens at
    /// [`Self::lane_start_ms`].
    #[must_use]
    pub fn with_lane_lead_ms(mut self, lead_ms: i64) -> Self {
        if let Some(lane) = &mut self.lane {
            lane.lead_ms = lead_ms.max(0);
        }
        self
    }

    /// Mark the lead as stopped at its cap
    /// ([`MAX_LEAD_SHARE`]): the inset
    /// farther out than it is a labelled gap, never an empty book.
    #[must_use]
    pub fn with_lane_lead_capped(mut self, capped: bool) -> Self {
        if let Some(lane) = &mut self.lane {
            lane.lead_capped = capped;
        }
        self
    }

    #[must_use]
    pub fn lane_lead_capped(&self) -> bool {
        self.lane.is_some_and(|lane| lane.lead_capped)
    }

    /// The market time before the lane's opening its book reaches over;
    /// zero when there is no lane or no lead.
    #[must_use]
    pub fn lane_lead_ms(&self) -> i64 {
        self.lane.map_or(0, |lane| lane.lead_ms)
    }

    /// Exchange timestamp where the live lane begins.
    ///
    /// Prints at or after it get the lane's own treatment; everything before it belongs
    /// to its bar's slot. `None` when this timeline follows no live edge.
    #[must_use]
    pub fn lane_start_ms(&self) -> Option<i64> {
        Some(self.lane?.start_ms)
    }

    /// Exchange timestamps where the live lane begins and ends. `None` when
    /// this timeline follows no live edge.
    #[must_use]
    pub fn lane_bounds_ms(&self) -> Option<(i64, i64)> {
        self.lane.map(|lane| (lane.start_ms, lane.end_ms))
    }

    /// The forming bar's slot `(start, end)` in market time while it
    /// stretches to the live edge, its end the later of the bar's own close
    /// and the edge; `None` when the last slot is not the newest bar's or
    /// no live edge is followed.
    #[must_use]
    pub fn forming_bounds_ms(&self) -> Option<(i64, i64)> {
        let slot = self
            .slots
            .last()
            .filter(|_| self.forming_stretches && self.lane.is_some())?;
        Some((slot.start_ms, slot.end_ms))
    }

    /// The automatic reference the lane's window was resolved against, for
    /// whoever has to scale something by how far the tape is from following
    /// the bars. `None` when this timeline follows no live edge.
    #[must_use]
    pub fn lane_reference_ms(&self) -> Option<i64> {
        Some(self.lane?.reference_ms)
    }

    /// Position of the live edge, which is the lane's right edge whenever a
    /// lane exists. Marks never sit to its right.
    #[must_use]
    pub fn live_now_position(&self) -> Option<TimelinePosition> {
        self.locate_clamped(self.lane?.end_ms)
    }

    /// Where the part of the chart that is still moving begins.
    ///
    /// Everything at or after it is redrawn from the tape on every frame: the
    /// prints rolling through the lane, and the bar still taking orders. What
    /// comes before it is finished — its bars are closed and their prints are
    /// all in — so it can be reused until the layout itself changes.
    ///
    /// Where a bar covers the boundary, the answer snaps back to its open
    /// time so that the two halves never summarize partial copies of that bar.
    /// Full lane coverage can begin before the supplied bars; that earlier
    /// tape begins at its own edge. Once the supplied bars end before the
    /// tape — candles panned back into history — the half rebuilt every
    /// frame is the tape alone, however far back the candles are: cut on the
    /// window's own grid, so the seam holds still while the tape rolls and
    /// steps once per window, and never back into the candles on screen.
    #[must_use]
    pub fn live_boundary_ms(&self) -> Option<i64> {
        /// How many seam positions a window holds where the tape starts
        /// before the bars: the live half rereads at most one more of them.
        const SEAM_STEPS_PER_WINDOW: i64 = 8;
        let newest = self.slots.last()?;
        if let Some(lane) = self.lane.filter(|_| self.full_lane_coverage)
            && newest.end_ms <= lane.start_ms
        {
            let window = (lane.end_ms - lane.start_ms).max(1);
            let grid = lane.start_ms - lane.start_ms.rem_euclid(window);
            return Some(grid.max(newest.end_ms));
        }
        let from = self
            .lane
            .map_or(newest.start_ms, |lane| lane.start_ms.min(newest.start_ms));
        // A tape that reaches before every bar on screen starts the live half
        // at its own edge, which moves every frame; snapped down to an eighth
        // of its window, the seam holds still while the tape rolls, so the
        // settled half stays cached, and the live half reads at most an
        // eighth more of the tape.
        if self.full_lane_coverage && from < self.slots.first()?.start_ms {
            let step = self.lane.map_or(1, |lane| {
                ((lane.end_ms - lane.start_ms) / SEAM_STEPS_PER_WINDOW).max(1)
            });
            return Some(from - from.rem_euclid(step));
        }
        let partition = self.slots.partition_point(|slot| slot.start_ms <= from);
        Some(self.slots[partition.saturating_sub(1)].start_ms)
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Number of equal-width regions the normalized x axis is divided into:
    /// one per bar, plus the lane when there is one.
    #[must_use]
    pub fn region_count(&self) -> usize {
        self.slots.len() + usize::from(self.lane.is_some())
    }

    /// Inclusive timestamp bounds represented by the timeline.
    #[must_use]
    pub fn timestamp_range(&self) -> Option<(i64, i64)> {
        let start = self.slots.first()?.start_ms;
        let start = if self.full_lane_coverage {
            self.lane.map_or(start, |lane| start.min(lane.start_ms))
        } else {
            start
        };
        let end = self.slots.last()?.end_ms;
        Some((start, self.lane.map_or(end, |lane| end.max(lane.end_ms))))
    }

    /// Locate a timestamp. Values outside coverage return `None`.
    #[must_use]
    pub fn locate(&self, timestamp_ms: i64) -> Option<TimelinePosition> {
        if !self.covers(timestamp_ms) {
            return None;
        }
        Some(self.locate_in_range(timestamp_ms))
    }

    /// Whether any region of this timeline represents `timestamp_ms`.
    ///
    /// Between the last bar slot and the lane there can be market time nothing
    /// represents (candles panned into history); its prints are dropped rather than
    /// drawn at the edge of a bar they never belonged to.
    #[must_use]
    fn covers(&self, timestamp_ms: i64) -> bool {
        let Some((first, last)) = self.timestamp_range() else {
            return false;
        };
        if timestamp_ms < first || timestamp_ms > last {
            return false;
        }
        let slots_end = self.slots.last().map_or(i64::MIN, |slot| slot.end_ms);
        timestamp_ms <= slots_end || self.in_lane(timestamp_ms)
    }

    #[must_use]
    fn in_lane(&self, timestamp_ms: i64) -> bool {
        self.lane
            .is_some_and(|lane| timestamp_ms >= lane.start_ms && timestamp_ms <= lane.end_ms)
    }

    /// Locate a timestamp in its bar's slot, ignoring the lane.
    ///
    /// The lane wins in [`locate`](Self::locate), where a raw print belongs while on
    /// the tape; a closed bar's summary is about the bar, so it asks for the slot.
    #[must_use]
    pub fn locate_in_slot(&self, timestamp_ms: i64) -> Option<TimelinePosition> {
        self.covers(timestamp_ms)
            .then(|| self.slot_position(timestamp_ms))
    }

    /// The bar slot a timestamp falls in, or `None` when no slot this
    /// timeline holds spans it. Unlike [`locate_in_slot`](Self::locate_in_slot)
    /// it never clamps: a print past the last bar on screen is in a bar this timeline
    /// does not have.
    #[must_use]
    pub fn slot_at(&self, timestamp_ms: i64) -> Option<SlotSpan> {
        let partition = self
            .slots
            .partition_point(|slot| slot.start_ms <= timestamp_ms);
        let index = partition.checked_sub(1)?;
        let slot = self.slots[index];
        (timestamp_ms <= slot.end_ms).then_some(SlotSpan {
            index,
            bar_index: slot.bar_index,
            start_ms: slot.start_ms,
            end_ms: slot.end_ms,
        })
    }

    fn slot_position(&self, timestamp_ms: i64) -> TimelinePosition {
        let partition = self
            .slots
            .partition_point(|slot| slot.start_ms <= timestamp_ms);
        let slot_index = partition.saturating_sub(1).min(self.slots.len() - 1);
        let slot = self.slots[slot_index];
        let span = (slot.end_ms - slot.start_ms).max(1) as f64;
        let fraction = ((timestamp_ms - slot.start_ms) as f64 / span).clamp(0.0, 1.0);
        TimelinePosition {
            bar_index: slot.bar_index,
            fraction,
            normalized: (slot_index as f64 + fraction) / self.region_count() as f64,
        }
    }

    /// The bar slots a time range touches, in order.
    ///
    /// Which bars a run was resting through, and for how much of each. Empty when the
    /// range falls entirely outside the represented bars.
    pub fn slots_between(&self, start_ms: i64, end_ms: i64) -> impl Iterator<Item = SlotSpan> + '_ {
        let first = self
            .slots
            .partition_point(|slot| slot.end_ms <= start_ms)
            .min(self.slots.len());
        let last = self.slots.partition_point(|slot| slot.start_ms < end_ms);
        self.slots[first..last.max(first)]
            .iter()
            .enumerate()
            .map(move |(offset, slot)| SlotSpan {
                index: first + offset,
                bar_index: slot.bar_index,
                start_ms: slot.start_ms,
                end_ms: slot.end_ms,
            })
    }

    /// Normalized x of a whole slot: `[left, right)` of its region.
    #[must_use]
    pub fn slot_bounds(&self, index: usize) -> (f64, f64) {
        let regions = self.region_count().max(1) as f64;
        (index as f64 / regions, (index + 1) as f64 / regions)
    }

    /// Locate a timestamp inside the lane, clipping it to the lane's own
    /// window. `None` when this timeline has no lane.
    #[must_use]
    pub fn locate_in_lane_clamped(&self, timestamp_ms: i64) -> Option<TimelinePosition> {
        let lane = self.lane?;
        Some(self.locate_in_range(timestamp_ms.clamp(lane.start_ms, lane.end_ms)))
    }

    /// Locate a timestamp after clipping it to the timeline bounds.
    #[must_use]
    pub fn locate_clamped(&self, timestamp_ms: i64) -> Option<TimelinePosition> {
        let (first, last) = self.timestamp_range()?;
        Some(self.locate_in_range(timestamp_ms.clamp(first, last)))
    }

    fn locate_in_range(&self, timestamp_ms: i64) -> TimelinePosition {
        // Pick the last slot whose start is <= the timestamp (at an exact boundary,
        // the new bar). Resolved even for a lane print: the closed-bar summary
        // groups on its bar, and it is drawn in that slot once it leaves the window.
        let partition = self
            .slots
            .partition_point(|slot| slot.start_ms <= timestamp_ms);
        let slot_index = partition.saturating_sub(1).min(self.slots.len() - 1);
        let slot = self.slots[slot_index];
        // Inside the rolling window the lane wins over the bar slot, however many
        // bars the window spans.
        let (index, start_ms, end_ms) = match self.lane {
            Some(lane) if timestamp_ms >= lane.start_ms => {
                (self.slots.len(), lane.start_ms, lane.end_ms)
            }
            _ => (slot_index, slot.start_ms, slot.end_ms),
        };
        let span = (end_ms - start_ms).max(1) as f64;
        let fraction = ((timestamp_ms - start_ms) as f64 / span).clamp(0.0, 1.0);
        TimelinePosition {
            bar_index: slot.bar_index,
            fraction,
            normalized: (index as f64 + fraction) / self.region_count() as f64,
        }
    }
}

#[cfg(test)]
#[path = "timeline_late_bar_tests.rs"]
mod timeline_late_bar_tests;

#[cfg(test)]
#[path = "timeline_tests.rs"]
mod timeline_tests;
