//! The tape's last projected dots, carried onto the clock and price axis a
//! moving frame paints: a drag, a zoom or the switch out of live moves what
//! was drawn by its market time and price, and projects nothing.

use std::sync::Arc;

use rust_decimal::prelude::ToPrimitive as _;

use crate::projection::tape::position_tape_with;
use crate::projection::{AggressionPrimitive, PastTape, PriceWindow, TapeDotFrame};

/// A tape frame's dots and the market time `[from_ms, until_ms]` they cover.
#[derive(Debug, Clone)]
pub struct CarriedTape {
    frame: Arc<TapeDotFrame>,
    prices: PriceWindow,
    covered: (i64, i64),
}

impl CarriedTape {
    /// `frame`, projected over `covered` on the price window `prices`. With
    /// `previous`, the dots it drew outside `covered` and within one span of
    /// it are kept, so panning back over them shows them again.
    #[must_use]
    pub fn new(
        frame: Arc<TapeDotFrame>,
        prices: PriceWindow,
        covered: (i64, i64),
        previous: Option<&Self>,
    ) -> Self {
        let mut carried = Self {
            frame,
            prices,
            covered,
        };
        if let Some(previous) = previous {
            carried.absorb(previous);
        }
        carried
    }

    /// The market time these dots cover.
    #[must_use]
    pub fn covered(&self) -> (i64, i64) {
        self.covered
    }

    /// The tape's dots on the window of `window_ms` ending at `now_ms` and on
    /// `prices`, between `left_x` and one, with `marks`' candle dots passed
    /// through: an affine move of each dot's centre by its market time and
    /// price, its size kept.
    #[must_use]
    pub fn onto(
        &self,
        (now_ms, window_ms): (i64, i64),
        prices: PriceWindow,
        left_x: f64,
        marks: &[AggressionPrimitive],
    ) -> TapeDotFrame {
        let price_y = PriceShift::new(self.prices, prices);
        let mut shown: Vec<_> = (self.frame.marks.iter())
            .filter(|mark| mark.live)
            .cloned()
            .collect();
        position_tape_with(&mut shown, now_ms, window_ms, left_x, None);
        shown.retain(|mark| (left_x..=1.0).contains(&mark.x));
        for mark in &mut shown {
            mark.y = price_y.y(mark.y);
        }
        shown.extend(marks.iter().filter(|mark| !mark.live).cloned());
        TapeDotFrame {
            marks: shown,
            max_radius: self.frame.max_radius,
            full_quantity: self.frame.full_quantity,
        }
    }

    /// Keep `previous`'s dots outside this frame's span and within one span
    /// of it, moved onto this frame's prices, and widen the span over them
    /// where the two touch.
    fn absorb(&mut self, previous: &Self) {
        let (from, until) = self.covered;
        let span = (until - from).max(1);
        // A group the span's edge cut shares prints with one drawn now.
        let drawn: std::collections::BTreeSet<u64> = (self.frame.marks.iter())
            .flat_map(|mark| mark.agg_ids.iter().copied())
            .collect();
        let outside = |mark: &&AggressionPrimitive| {
            let at = centroid_ms(mark);
            mark.live
                && (at < from || at > until)
                && at >= from - span
                && at <= until + span
                && !mark.agg_ids.iter().any(|id| drawn.contains(id))
        };
        let price_y = PriceShift::new(previous.prices, self.prices);
        let kept: Vec<_> = (previous.frame.marks.iter())
            .filter(outside)
            .map(|mark| AggressionPrimitive {
                y: price_y.y(mark.y),
                ..mark.clone()
            })
            .collect();
        if kept.is_empty() {
            return;
        }
        let (old_from, old_until) = previous.covered;
        if old_from <= until && old_until >= from {
            self.covered = (
                from.min(old_from).max(from - span),
                until.max(old_until).min(until + span),
            );
        }
        let mut frame = (*self.frame).clone();
        frame.marks.extend(kept);
        self.frame = Arc::new(frame);
    }
}

impl PastTape {
    /// [`Self::settled_through_ms`] of a tape published while it still folds.
    pub(crate) const PARTIAL: i64 = i64::MIN;

    /// Whether its marks are only those folded so far, while its blocks name
    /// the whole stretch: no reason to drop a dot drawn on the rest.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.settled_through_ms == Self::PARTIAL
    }
}

/// A dot's execution centroid, which [`position_tape_with`] places it by.
fn centroid_ms(mark: &AggressionPrimitive) -> i64 {
    (mark.quantity > rust_decimal::Decimal::ZERO)
        .then(|| (mark.timestamp_quantity / mark.quantity).to_i64())
        .flatten()
        .unwrap_or(mark.last_timestamp_ms)
}

/// Normalized `y` on one price window as `y` on another: affine, so a dot
/// keeps the price it was drawn at.
struct PriceShift {
    scale: f64,
    offset: f64,
}

impl PriceShift {
    fn new(from: PriceWindow, to: PriceWindow) -> Self {
        let f = |value: rust_decimal::Decimal| value.to_f64().unwrap_or(0.0);
        let (from_high, from_span) = (f(from.high), f(from.high - from.low));
        let (to_high, to_span) = (f(to.high), f(to.high - to.low));
        if from_span <= 0.0 || to_span <= 0.0 {
            return Self {
                scale: 1.0,
                offset: 0.0,
            };
        }
        // price = from_high - y * from_span; y' = (to_high - price) / to_span.
        Self {
            scale: from_span / to_span,
            offset: (to_high - from_high) / to_span,
        }
    }

    fn y(&self, y: f64) -> f64 {
        self.offset + y * self.scale
    }
}

/// What the trader moves a held tape by: its held end, its window and the
/// frame's slots. The live clock and an autoscaled axis are not in it, so a
/// tick while held never counts as a move.
pub type TapeMotionKey = (i64, i64, usize);

/// Frames in a row a held tape keeps its key before it counts as still.
pub const TAPE_STILL_FRAMES: u32 = 3;

/// A held tape's past tape, by address, and the market time it asks dots
/// for: its window cut to the past tape's blocks.
pub type HeldAsk = (usize, (i64, i64));

/// Whether the tape moves this frame, and the dots carried while it does.
/// A held tape projects only once it stands still, and then only when its
/// zoom or past tape changed or it asks for time its dots do not cover: a
/// pan over drawn dots projects nothing ([`Self::carry`]). Motion is told
/// by data, the key and the shell's gesture flag, never by a clock.
#[derive(Debug, Default)]
pub struct MovingTape {
    key: Option<TapeMotionKey>,
    /// Frames opened since the key last changed or a gesture was on.
    still_frames: u32,
    gesture: bool,
    carried: Option<Arc<CarriedTape>>,
    /// The zoom, `(window_ms, slots)`, the carried dots were grouped at.
    carried_zoom: Option<(i64, usize)>,
    /// The past tape they were projected for, by address.
    projected_for: Option<usize>,
    projections: u64,
}

impl MovingTape {
    /// The shell's word that a pointer is down.
    pub fn note_gesture(&mut self, active: bool) {
        self.gesture = active;
    }

    /// Open a frame at `key`. It moves until [`TAPE_STILL_FRAMES`] frames
    /// in a row kept the key with no gesture on, so the gap between two
    /// wheel notches still counts as moving.
    pub fn open_frame(&mut self, key: TapeMotionKey) {
        let moved = self.key.replace(key) != Some(key);
        self.still_frames = if moved || self.gesture {
            0
        } else {
            self.still_frames.saturating_add(1)
        };
    }

    /// Whether the frame opened last moves.
    #[must_use]
    pub fn moving(&self) -> bool {
        self.still_frames < TAPE_STILL_FRAMES
    }

    /// The dots a held frame on `prices` paints in place of a projection:
    /// while it moves, while it has no past tape yet, and while its `ask` is
    /// one the carried dots answer, on their zoom and prices. Moving, it still
    /// projects once the dots carried cover less than half of an `ask` that
    /// fills half the window: a reply mid-drag shows its dots then, at most
    /// once per half window moved. `None` asks for a projection.
    #[must_use]
    pub fn carry(
        &self,
        held: bool,
        ask: Option<HeldAsk>,
        prices: Option<PriceWindow>,
    ) -> Option<Arc<CarriedTape>> {
        let carried = self.carried.as_ref().filter(|_| held)?;
        let answered = ask.is_some_and(|(past, (from, until))| {
            let (covered_from, covered_until) = carried.covered;
            self.projected_for == Some(past)
                && self.carried_zoom == self.zoom()
                && prices == Some(carried.prices)
                && (covered_from <= from && until <= covered_until)
        });
        let outrun = ask.is_some_and(|(_, (from, until))| {
            let window_ms = self.key.map_or(0, |(_, window_ms, _)| window_ms);
            let shown = until.min(carried.covered.1) - from.max(carried.covered.0);
            until > from && (until - from) * 2 >= window_ms && shown.max(0) * 2 < until - from
        });
        ((self.moving() && !outrun) || ask.is_none() || answered).then(|| Arc::clone(carried))
    }

    /// Whether the dots carried cover less than half of the window on their
    /// own zoom: the pane's kept groups may hold the rest of it.
    #[must_use]
    pub fn outrun(&self) -> bool {
        let (Some(carried), Some((end_ms, window_ms, _))) = (&self.carried, self.key) else {
            return false;
        };
        let from_ms = end_ms.saturating_sub(window_ms);
        let shown = end_ms.min(carried.covered.1) - from_ms.max(carried.covered.0);
        self.carried_zoom == self.zoom() && shown.max(0).saturating_mul(2) < window_ms
    }

    /// The dots carried last, whatever the zoom or prices they were drawn
    /// on, when any stands in `[from_ms, until_ms]`: a projection that lands
    /// none paints these in its place.
    #[must_use]
    pub fn last_carried(&self, (from_ms, until_ms): (i64, i64)) -> Option<Arc<CarriedTape>> {
        let shown = |mark: &AggressionPrimitive| {
            mark.live && (from_ms..=until_ms).contains(&centroid_ms(mark))
        };
        (self.carried.as_ref())
            .filter(|carried| carried.frame.marks.iter().any(shown))
            .cloned()
    }

    /// Keep `frame`, projected over `covered` on `prices`, as the dots to
    /// carry. A held tape (`past` its past tape's address) keeps the dots it
    /// carried outside `covered` too ([`CarriedTape::new`]); a live one only
    /// its own. Returns what to paint.
    pub fn projected(
        &mut self,
        frame: Arc<TapeDotFrame>,
        prices: PriceWindow,
        covered: (i64, i64),
        past: Option<usize>,
    ) -> Arc<CarriedTape> {
        self.projections += 1;
        let zoom = self.zoom();
        let previous =
            (self.carried.as_deref()).filter(|_| past.is_some() && self.carried_zoom == zoom);
        let carried = Arc::new(CarriedTape::new(frame, prices, covered, previous));
        self.projected_for = past;
        self.carried_zoom = zoom;
        self.carried = Some(Arc::clone(&carried));
        carried
    }

    /// The zoom, `(window_ms, slots)`, of the frame opened last.
    fn zoom(&self) -> Option<(i64, usize)> {
        self.key.map(|(_, window, slots)| (window, slots))
    }

    /// The carried dots are of settings since changed: they stay until a
    /// projection replaces them, and answer for no `ask` ([`Self::carry`]).
    pub fn restyle(&mut self) {
        self.carried_zoom = None;
        self.projected_for = None;
    }

    /// Drop the carried dots: another symbol, grouping or rows.
    pub fn clear(&mut self) {
        self.carried = None;
        self.carried_zoom = None;
        self.projected_for = None;
    }

    /// Tape projections since the pane opened.
    #[must_use]
    pub fn projections(&self) -> u64 {
        self.projections
    }
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;
