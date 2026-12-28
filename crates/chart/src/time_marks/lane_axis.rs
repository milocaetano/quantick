//! The tape lane's own time axis: whether the window caption keeps the
//! strip's centre or yields to the lag warning, which end the warning hugs,
//! and the round instants the tape's clock labels without landing on either.
//! Pure: the painter measures the captions and passes their widths in;
//! positions come out, in the window's points.

use crate::day_turn::TickLabels;
use crate::geometry::{TimeLabelFormat, label_fits};
use quantick_engine::civil::TzOffset;
use quantick_orderflow::projection::TapeHorizontalGeometry;

/// How the tape's clock writes an instant; the painter measures this
/// format's [`sample`](TimeLabelFormat::sample) for `label_w`.
pub const TAPE_CLOCK_FORMAT: TimeLabelFormat = TimeLabelFormat::Full;

/// Where the lane axis puts its two captions on one strip: left edges,
/// because the painter places a measured galley by its corner.
#[derive(Debug)]
pub struct LaneAxisLayout {
    left: f32,
    right: f32,
    gap: f32,
    /// The window caption's left edge, centred on the strip; `None` when it
    /// yields.
    pub window_x: Option<f32>,
    /// The lag warning's left edge, when one is up. It never yields.
    pub warning_x: Option<f32>,
    /// Spans `(left, right)` the clock's labels keep off.
    labelled: Vec<(f32, f32)>,
}

impl LaneAxisLayout {
    /// The captions on the strip `left..right`, from the window caption's
    /// width, the warning's when one is up, and the air `gap` between a
    /// caption and the strip's end or another caption.
    #[must_use]
    pub fn resolve(strip: (f32, f32), window_w: f32, warning_w: Option<f32>, gap: f32) -> Self {
        let (left, right) = strip;
        // Room the warning denies the window caption. Doubled, because the
        // window keeps the strip's own centre: a centred caption grows by half
        // its width towards each end, so it reaches the warning after only
        // half the distance, and subtracting the warning once would let a
        // mid-width lane draw the two on top of each other. Two gaps rather
        // than one for the same reason — one holds the warning off the
        // strip's end, the other is the space between the two captions.
        // Reserving a single gap left them legal at zero pixels apart.
        let taken = warning_w.map_or(0.0, |width| 2.0 * (width + 2.0 * gap));
        // A strip too narrow keeps the urgent caption and drops this one. The
        // window is a setting the trader chose and can read from the tape's
        // own menu; how old the newest mark is exists nowhere else. With no
        // warning up it still applies: half a word under a tape is not a
        // shorter way of saying the same thing.
        let window_x =
            (window_w + taken <= right - left).then(|| (left + right) / 2.0 - window_w / 2.0);
        let mut labelled: Vec<(f32, f32)> =
            window_x.map(|x| (x, x + window_w)).into_iter().collect();
        let warning_x = warning_w.map(|width| {
            // The clock keeps off where the warning stands when it fits.
            labelled.push((right - gap - width, right - gap));
            // Right, under the edge the missing marks should have reached —
            // unless it does not fit, and then hard left instead. The clip
            // decides *which end* gets cut, and for this caption that is the
            // difference between a shortened sentence and a wrong number. A
            // caption that runs out of room may say less; it may not say
            // something else.
            if width + 2.0 * gap <= right - left {
                right - gap - width
            } else {
                left + gap
            }
        });
        Self {
            left,
            right,
            gap,
            window_x,
            warning_x,
            labelled,
        }
    }

    /// The same strip while its left end is taken up to `free_from`: the clock
    /// keeps off it, a window caption it would cover yields, and the warning starts
    /// past it, its end cut where it does not fit.
    #[must_use]
    pub fn past(mut self, free_from: f32) -> Self {
        if free_from > self.left {
            self.window_x = self.window_x.filter(|x| *x >= free_from);
            self.warning_x = self.warning_x.map(|x| x.max(free_from));
            self.labelled.push((self.left, free_from - self.gap));
        }
        self
    }

    /// The tape's own clock under a tape-only pane: round instants of the
    /// window ending at `end_ms`, as `(centre x, text)` oldest first, at their
    /// place on the strip with the newest at the live edge, none crossing the
    /// strip's ends or a caption. `label_w` is one [`TAPE_CLOCK_FORMAT`]
    /// label's measured width.
    #[must_use]
    pub fn tape_clock_marks(
        &self,
        end_ms: i64,
        window_ms: i64,
        tz: TzOffset,
        geometry: TapeHorizontalGeometry,
        label_w: f32,
    ) -> Vec<(f32, String)> {
        let room = (geometry.span_px / (label_w + 2.0 * self.gap)).floor();
        if window_ms <= 0 || !room.is_finite() || room < 1.0 {
            return Vec::new();
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let max_labels = room as usize;
        let start_ms = end_ms.saturating_sub(window_ms);
        #[allow(clippy::cast_precision_loss)]
        let x_of =
            |instant: i64| self.left + geometry.x((instant - start_ms) as f64 / window_ms as f64);
        // Fed only the labels kept: the first in a new day names it, seeded by
        // the window's start so the turn is named once the old day scrolls off.
        let mut ticks = TickLabels::new(tz, TAPE_CLOCK_FORMAT, Some(start_ms));
        let half = label_w * 0.5;
        quantick_orderflow::lane_time_ticks(end_ms, window_ms, max_labels)
            .into_iter()
            .filter_map(|instant| {
                let x = x_of(instant);
                let clear = half + self.gap;
                let lands = |&(left, right): &(f32, f32)| x - clear <= right && left <= x + clear;
                (label_fits(x, label_w, self.left, self.right) && !self.labelled.iter().any(lands))
                    .then(|| (x, ticks.label_at(instant)))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "lane_axis_tests.rs"]
mod lane_axis_tests;
