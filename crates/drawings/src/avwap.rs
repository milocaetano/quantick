//! Refresh pass for anchored-VWAP drawings.
//!
//! The drawing owns *where* (one anchor, a bar on the tape); the
//! [`AnchoredVwap`](quantick_indicators::native::AnchoredVwap) kernel owns
//! *what*, replayed over the pane's bars into the payload's cache. Runs once
//! per frame per pane before the drawings paint; it replays only on a cache
//! key miss (one comparison per object otherwise).
//!
//! Rate: a miss replays from the anchor to the live edge, O(bars since
//! anchor); the timeline key moves on live input and rebuilds. Never on the
//! per-trade path.

use crate::anchored::{AnchoredAverage, AverageInputs, AverageRequest};
use quantick_engine::Bar;

use quantick_chart::state::ChartState;

use crate::{AvwapPayload, DrawingTool, Drawings};

/// The registry id of the anchored-VWAP tool.
pub const TOOL_ID: &str = "anchored-vwap";

/// Everything one refresh reads. The kernel folds prefix candles like any
/// other bar: a candle carries the volume and OHLC the average needs.
pub struct RefreshInputs<'a> {
    pub state: &'a ChartState,
    /// Venue-history bars in front of the trade-derived series.
    pub prefix: &'a [Bar],
}

/// Bring every anchored-VWAP drawing's cached rows up to date.
///
/// Mutates only derived payload state (`AvwapCache`), excluded from payload
/// equality, so it is never an undo step.
pub fn refresh(drawings: &mut Drawings<DrawingTool>, inputs: &RefreshInputs<'_>) {
    let core = AverageInputs {
        closed: inputs.state.bars(),
        partial: inputs.state.partial(),
        prefix: inputs.prefix,
        timeline_revision: inputs.state.timeline_revision(),
    };
    for drawing in drawings.shown_mut() {
        if drawing.tool.id() != TOOL_ID {
            continue;
        }
        let Some(anchor_bar) = drawing.points.first().map(|point| point.bar) else {
            continue;
        };
        let Some(payload) = drawing.payload.as_any_mut().downcast_mut::<AvwapPayload>() else {
            continue;
        };
        AnchoredAverage::refresh(
            &mut payload.cache,
            AverageRequest {
                anchor_bar,
                source: payload.source,
                bands: payload.bands,
            },
            &core,
        );
    }
}

#[cfg(test)]
#[path = "avwap_tests.rs"]
mod avwap_tests;
