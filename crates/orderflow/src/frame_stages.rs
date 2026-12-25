//! Where an order-flow pane's frame time goes: the stages its frame runs, the
//! laps one frame measured, and a bounded window of recent frames per stage.
//!
//! Contract: this crate reads no clock. The shell times each stage
//! (`quantick_shell_runtime::metrics::StageClock`) and hands the durations in;
//! composition code below the shell only says where a stage ends, through
//! [`StageMarks`]. The pane holds one [`FrameStageTimings`]; the
//! `health.summary` scope reads its [`FrameStageTimings::readings`].

use std::collections::VecDeque;
use std::time::Duration;

/// One stage of an order-flow pane's frame, in the order a frame runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FrameStage {
    /// FLOW's tick executions placed over the visible slots.
    FlowExecutions,
    /// The projection request assembled: the published frame synced and the
    /// held tape end reclamped.
    Request,
    /// Unpublished prints overlaid on the published frame
    /// ([`PaneTape::complete_frame`](crate::pane_tape::PaneTape::complete_frame)).
    /// It counts no primitives: a pending print the worker publishes leaves
    /// for the frame that draws it, which a count would read as a blink.
    PendingTape,
    /// The frame's bubbles placed once, for the depth pass to carve around.
    BubblePlacement,
    /// Resting-liquidity heat cells, the held tape's past book included.
    HeatCells,
    /// Coverage gaps and the catching-up placeholder.
    Coverage,
    /// Best bid and ask lines.
    BboLines,
    /// The live lane's marks.
    LaneMarks,
    /// Liquidity events beside the heat.
    LiquidityEvents,
    /// Aggression bubbles and the held tape's edge.
    Bubbles,
    /// The footprint over the candles.
    Footprint,
    /// The pane's scene layers handed to the window's painter as shapes.
    /// Tessellation and upload run once for the whole window after every
    /// pane, so they are in `frame.cpu_*`, never here.
    Paint,
}

const STAGES: usize = 12;

/// Frames each stage's window keeps: about two seconds at 60 fps.
pub const STAGE_WINDOW_FRAMES: usize = 120;

impl FrameStage {
    pub const ALL: [Self; STAGES] = [
        Self::FlowExecutions,
        Self::Request,
        Self::PendingTape,
        Self::BubblePlacement,
        Self::HeatCells,
        Self::Coverage,
        Self::BboLines,
        Self::LaneMarks,
        Self::LiquidityEvents,
        Self::Bubbles,
        Self::Footprint,
        Self::Paint,
    ];

    /// The stage's wire code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::FlowExecutions => "flow_executions",
            Self::Request => "request",
            Self::PendingTape => "pending_tape",
            Self::BubblePlacement => "bubble_placement",
            Self::HeatCells => "heat_cells",
            Self::Coverage => "coverage",
            Self::BboLines => "bbo_lines",
            Self::LaneMarks => "lane_marks",
            Self::LiquidityEvents => "liquidity_events",
            Self::Bubbles => "bubbles",
            Self::Footprint => "footprint",
            Self::Paint => "paint",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// Where a frame's stages end. Composition code marks; the shell's clock
/// measures from the previous mark. `()` marks nothing.
pub trait StageMarks {
    /// `stage` ended now, having drawn `primitives` scene primitives; `None`
    /// when the stage draws none it can count.
    fn ended(&mut self, stage: FrameStage, primitives: Option<usize>);
}

impl StageMarks for () {
    fn ended(&mut self, _: FrameStage, _: Option<usize>) {}
}

/// Records every mark in order, for the tests that check where stages end.
#[cfg(any(test, feature = "test-support"))]
impl StageMarks for Vec<(FrameStage, Option<usize>)> {
    fn ended(&mut self, stage: FrameStage, primitives: Option<usize>) {
        self.push((stage, primitives));
    }
}

/// One stage's cost within one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lap {
    pub elapsed: Duration,
    pub primitives: Option<usize>,
}

/// One frame's laps, summed per stage: a stage run twice in a frame (the
/// depth and bubble passes both paint) is one lap with both costs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameLaps([Option<Lap>; STAGES]);

impl FrameLaps {
    pub fn add(&mut self, stage: FrameStage, elapsed: Duration, primitives: Option<usize>) {
        let lap = self.0[stage.index()].get_or_insert_with(Lap::default);
        lap.elapsed = lap.elapsed.saturating_add(elapsed);
        lap.primitives = match (lap.primitives, primitives) {
            (Some(sum), Some(more)) => Some(sum.saturating_add(more)),
            (sum, more) => sum.or(more),
        };
    }

    #[must_use]
    pub fn get(&self, stage: FrameStage) -> Option<Lap> {
        self.0[stage.index()]
    }

    fn laps(&self) -> impl Iterator<Item = (FrameStage, Lap)> + '_ {
        FrameStage::ALL
            .into_iter()
            .filter_map(|stage| self.get(stage).map(|lap| (stage, lap)))
    }
}

/// A stage's recent frames: its average and worst cost, the primitives its
/// newest frame drew, and its blinks since the pane opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageReading {
    pub stage: FrameStage,
    pub average: Duration,
    pub worst: Duration,
    /// Frames the window holds for this stage, at most [`STAGE_WINDOW_FRAMES`].
    pub frames: usize,
    pub primitives: Option<usize>,
    /// Frames that drew fewer than half the primitives of both the frame
    /// before and the frame after: marks gone for one frame and back, which
    /// a trader sees as a blink.
    pub blinks: u64,
}

/// The fewest primitives a frame must draw for a dip below it to count as a
/// blink: a stage drawing a handful flickers by design as marks come and go.
const BLINK_FLOOR: usize = 8;

#[derive(Clone, Debug, Default)]
struct StageWindow {
    elapsed: VecDeque<Duration>,
    primitives: Option<usize>,
    /// The primitives of the frame before the newest.
    before: Option<usize>,
    blinks: u64,
}

impl StageWindow {
    /// Take a closed frame's primitives: the newest frame before it was a
    /// blink when it drew under half of both neighbours.
    fn count(&mut self, primitives: Option<usize>) {
        if let (Some(before), Some(dip), Some(after)) = (self.before, self.primitives, primitives) {
            let under = |side: usize| side >= BLINK_FLOOR && dip.saturating_mul(2) < side;
            if under(before) && under(after) {
                self.blinks = self.blinks.saturating_add(1);
            }
        }
        self.before = self.primitives;
        self.primitives = primitives;
    }
}

/// A pane's frame-stage timings: the frame being measured, and a window of
/// the last [`STAGE_WINDOW_FRAMES`] frames each stage ran in.
#[derive(Clone, Debug, Default)]
pub struct FrameStageTimings {
    open: FrameLaps,
    windows: [StageWindow; STAGES],
}

impl FrameStageTimings {
    /// Add `laps` to the frame being measured.
    pub fn absorb(&mut self, laps: &FrameLaps) {
        for (stage, lap) in laps.laps() {
            self.open.add(stage, lap.elapsed, lap.primitives);
        }
    }

    /// End the frame being measured: each stage it ran joins its window.
    pub fn close_frame(&mut self) {
        for (stage, lap) in std::mem::take(&mut self.open).laps() {
            let window = &mut self.windows[stage.index()];
            if window.elapsed.len() == STAGE_WINDOW_FRAMES {
                window.elapsed.pop_front();
            }
            window.elapsed.push_back(lap.elapsed);
            window.count(lap.primitives);
        }
    }

    /// Every stage with a closed frame, in [`FrameStage::ALL`] order.
    #[must_use]
    pub fn readings(&self) -> Vec<StageReading> {
        FrameStage::ALL
            .into_iter()
            .filter_map(|stage| {
                let window = &self.windows[stage.index()];
                let frames = window.elapsed.len();
                let total: Duration = window.elapsed.iter().sum();
                Some(StageReading {
                    stage,
                    average: total / u32::try_from(frames).ok().filter(|&n| n > 0)?,
                    worst: window.elapsed.iter().copied().max()?,
                    frames,
                    primitives: window.primitives,
                    blinks: window.blinks,
                })
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "frame_stages_tests.rs"]
mod tests;
